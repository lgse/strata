// SPDX-License-Identifier: MIT

mod mount_lanes;
mod multi_root;
mod performance;
mod refresh;

use std::{
    collections::HashSet,
    fs,
    path::{Path, PathBuf},
    time::{Duration, SystemTime},
};

mod scope;

use super::{
    PathAdmission, RefusedFolders, SearchEvent, SearchItem, SearchLimits, admit_path,
    fuzzy_score_normalized, fuzzy_subsequence_score, index_folder_paths, index_tree, index_trees,
    index_trees_with_budget, index_trees_with_budget_and_exclusions, index_trees_with_exclusions,
    index_trees_with_scheduler_budget,
};

fn score_path(path: &str, query: &str, root: &Path) -> Option<i64> {
    let query = crate::services::search::fold_for_search(query);
    fuzzy_score_normalized(&SearchItem::new(PathBuf::from(path), root, false), &query)
}

fn index_tree_with_budget(
    root: PathBuf,
    show_hidden: bool,
    max_entries: usize,
    max_depth: usize,
    time_budget: Duration,
) -> (super::SearchHandle, std::sync::mpsc::Receiver<SearchEvent>) {
    index_trees_with_budget(vec![root], show_hidden, max_entries, max_depth, time_budget)
}

#[test]
fn exact_names_rank_above_substrings_and_fuzzy_matches() {
    let root = Path::new("/home/me");
    let exact = score_path("/home/me/notes", "notes", root).expect("an exact name should match");
    let substring =
        score_path("/home/me/my-notes.txt", "notes", root).expect("a name substring should match");
    let fuzzy = score_path("/home/me/nested-object-types.rs", "notes", root)
        .expect("an ordered fuzzy subsequence should match");
    assert!(exact > substring);
    assert!(substring > fuzzy);
}

#[test]
fn multi_word_match_tiers_survive_long_paths_depth_and_fuzzy_bonuses() {
    let root = Path::new("/fixture");
    let long_parent = [
        "a".repeat(100),
        "b".repeat(100),
        "c".repeat(100),
        "d".repeat(100),
    ]
    .join("/");
    for (query, stronger, weaker) in [
        (
            "duck txt",
            format!("{}{}duck txt.md", "a/".repeat(63), "x".repeat(200)),
            "duck txt archive/notes.md".to_owned(),
        ),
        (
            "duck txt",
            format!("{long_parent}/duck txt/notes.md"),
            "ducks_in_the_pool.txt".to_owned(),
        ),
        (
            "duck txt",
            format!("{}duck{}.txt", "a/".repeat(63), "x".repeat(92)),
            "duck/notes.txt".to_owned(),
        ),
        (
            "abcdefghijklmnopqrstuvwx yzabcdefghij",
            "abcdefghijklmnopqrstuvwx/yzabcdefghij".to_owned(),
            "abcdefghijklmnopqrstu_vwx yzabcdefghij.md".to_owned(),
        ),
    ] {
        let stronger_score = score_path(&root.join(&stronger).to_string_lossy(), query, root)
            .expect("stronger match");
        let weaker_score =
            score_path(&root.join(&weaker).to_string_lossy(), query, root).expect("weaker match");
        assert!(
            stronger_score > weaker_score,
            "query={query:?}: {stronger:?} ({stronger_score}) must outrank {weaker:?} ({weaker_score})",
        );
    }
}

#[test]
fn cat_01_name_matches_rank_above_fuzzy_bucket_paths() {
    let root = Path::new("/fixture");
    let exact_prefix = score_path("/fixture/Cats/cat-01-photo.jpg", "cat-01", root)
        .expect("the exact name prefix should match");
    let fuzzy_bucket = score_path("/fixture/bucket-cat/file-01-noise.jpg", "cat-01", root)
        .expect("the bucket path should fuzzy match");
    assert!(exact_prefix > fuzzy_bucket);
    assert!(score_path("/fixture/Cats/cat-02-photo.jpg", "cat-01", root).is_none());
}

#[test]
fn contiguous_multibyte_matches_outrank_separated_ones() {
    let contiguous = fuzzy_subsequence_score("éa", "éa").expect("a contiguous match");
    let separated = fuzzy_subsequence_score("é_a", "éa").expect("a separated match");
    assert!(contiguous > separated);

    let contiguous = fuzzy_subsequence_score("配置", "配置").expect("a contiguous match");
    let separated = fuzzy_subsequence_score("配/置", "配置").expect("a separated match");
    assert!(contiguous > separated);
}

#[test]
fn nearby_duplicate_names_rank_first_without_overriding_match_quality() {
    let root = Path::new("/fixture/Videos");
    let score = |path, query| score_path(path, query, root).expect("fixture should match");
    assert!(
        score("/fixture/Videos/recording.mp4", "recording")
            > score("/fixture/Videos/archive/recording.mp4", "recording")
    );
    assert!(
        score("/fixture/Videos/archive/recording.mp4", "recording.mp4")
            > score("/fixture/Videos/old-recording.mp4", "recording.mp4")
    );
}

#[test]
fn recursive_results_stay_in_the_root_and_rank_nearby_duplicates_first() {
    let fixture = unique_fixture_root("nearby-results");
    let root = fixture.join("Videos");
    fs::create_dir_all(root.join("archive/deep")).expect("create nested fixture");
    for path in [
        fixture.join("recording.mp4"),
        root.join("recording.mp4"),
        root.join("archive/recording.mp4"),
        root.join("archive/deep/recording.mp4"),
    ] {
        fs::write(path, b"fixture").expect("create matching file");
    }
    let (search, events) = index_tree(root.clone(), false);
    search.query("recording.mp4");
    let SearchEvent::Results { items, .. } =
        wait_for_results(&events).expect("search should return results");
    assert_eq!(
        items
            .iter()
            .map(|item| item.path.clone())
            .collect::<Vec<_>>(),
        vec![
            root.join("recording.mp4"),
            root.join("archive/recording.mp4"),
            root.join("archive/deep/recording.mp4"),
        ]
    );
    drop(search);
    fs::remove_dir_all(fixture).expect("remove fixture");
}

#[test]
fn completed_index_returns_only_the_best_bounded_matches() {
    let root = unique_fixture_root("bounded-best-matches");
    fs::create_dir_all(&root).expect("create fixture");
    fs::write(root.join("needle"), b"best match").expect("write exact match");
    // Created last-first, so walk order disagrees with name order on any file system.
    for position in (0..120).rev() {
        fs::write(root.join(format!("needle-{position:03}")), b"candidate")
            .expect("write candidate");
    }

    let (search, events) = index_tree(root.clone(), false);
    let SearchEvent::Results { indexing, .. } = events
        .recv_timeout(Duration::from_secs(2))
        .expect("index completion");
    assert!(!indexing);
    search.query("needle");
    let event = wait_for_results(&events);

    drop(search);
    fs::remove_dir_all(&root).expect("remove fixture");

    let Some(SearchEvent::Results { items, .. }) = event else {
        panic!("the worker should publish bounded results");
    };
    let expected = std::iter::once("needle".to_owned())
        .chain((0..99).map(|position| format!("needle-{position:03}")))
        .collect::<Vec<_>>();
    assert_eq!(
        items
            .iter()
            .map(|item| item.name.clone())
            .collect::<Vec<_>>(),
        expected,
        "equal scores keep and list the first names, not the first walked"
    );
}

#[test]
fn appended_equal_scores_insert_in_name_order_within_the_limit() {
    let root = Path::new("/fixture");
    let mut matches = Vec::new();
    for name in ["gamma", "alpha", "delta", "beta"] {
        let item = SearchItem::new(root.join(name), root, false);
        super::scoring::insert_match_with_limit(&mut matches, 7, &item, 3);
    }
    assert_eq!(
        matches
            .iter()
            .map(|(_, item)| item.name.as_str())
            .collect::<Vec<_>>(),
        ["alpha", "beta", "delta"]
    );
}

#[test]
fn searches_of_the_same_tree_share_an_index_but_keep_independent_queries() {
    let root = unique_fixture_root("shared-index");
    fs::create_dir_all(&root).expect("create fixture");
    fs::write(root.join("alpha-only"), b"alpha").expect("write alpha fixture");
    fs::write(root.join("beta-only"), b"beta").expect("write beta fixture");

    let (alpha_search, alpha_events) = index_tree(root.clone(), false);
    let (beta_search, beta_events) = index_tree(root.clone(), false);
    assert!(std::sync::Arc::ptr_eq(
        &alpha_search.index,
        &beta_search.index
    ));
    alpha_search.query("alpha-only");
    beta_search.query("beta-only");
    let alpha_event = wait_for_results(&alpha_events);
    let beta_event = wait_for_results(&beta_events);

    drop((alpha_search, beta_search));
    fs::remove_dir_all(&root).expect("remove fixture");

    let Some(SearchEvent::Results {
        items: alpha_items, ..
    }) = alpha_event
    else {
        panic!("the alpha session should publish results");
    };
    let Some(SearchEvent::Results {
        items: beta_items, ..
    }) = beta_event
    else {
        panic!("the beta session should publish results");
    };
    assert_eq!(
        alpha_items.first().map(|item| item.name.as_str()),
        Some("alpha-only")
    );
    assert_eq!(
        beta_items.first().map(|item| item.name.as_str()),
        Some("beta-only")
    );
}

#[test]
fn searches_relative_path_fragments_and_rejects_non_matches() {
    let candidate = "/home/me/themes/azure/colors.toml";
    assert!(score_path(candidate, "themes/azure", Path::new("/home/me")).is_some());
    assert!(score_path(candidate, "definitely-missing", Path::new("/home/me")).is_none());
}

#[test]
fn background_index_returns_results_for_queries_received_while_walking() {
    let unique = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .expect("the system clock should be after the Unix epoch")
        .as_nanos();
    let root = std::env::temp_dir().join(format!("strata-search-{unique}"));
    fs::create_dir_all(root.join("nested")).expect("the search fixture should be created");
    fs::write(root.join("nested/needle.txt"), b"result")
        .expect("the search fixture file should be written");

    let (search, events) = index_tree(root.clone(), false);
    search.query("needle");
    let found = (0..20).any(|_| {
        events.recv_timeout(Duration::from_millis(100)).is_ok_and(
            |SearchEvent::Results { query, items, .. }| {
                query == "needle" && items.iter().any(|item| item.name == "needle.txt")
            },
        )
    });

    drop(search);
    fs::remove_dir_all(root).expect("the search fixture should be removed");
    assert!(found, "the worker should publish the matching indexed file");
}

#[test]
fn nfc_queries_match_nfd_names_in_both_directions() {
    let root = Path::new("/fixture");
    let nfc = "/fixture/r\u{e9}sum\u{e9}.txt";
    let nfd = "/fixture/re\u{301}sume\u{301}.txt";
    let nfc_query = "r\u{e9}sum\u{e9}";
    let nfd_query = "re\u{301}sume\u{301}";
    for (path, query) in [(nfc, nfd_query), (nfd, nfc_query), (nfd, nfd_query)] {
        let score = score_path(path, query, root).expect("the normalized query should match");
        let substring =
            score_path(path, "sum", root).expect("the ascii substring should still match");
        assert!(score > substring, "{path:?}, {query:?}");
    }
    let nfc_name_score = score_path(nfc, nfc_query, root).expect("the NFC name should match");
    let nfd_name_score = score_path(nfd, nfd_query, root).expect("the NFD name should match");
    assert_eq!(nfc_name_score, nfd_name_score);
}

#[test]
fn background_index_returns_nfc_queries_against_nfd_filenames() {
    let root = unique_fixture_root("nfc-nfd-matching");
    fs::create_dir_all(&root).expect("the search fixture should be created");
    fs::write(root.join("re\u{301}sume\u{301}.txt"), b"fixture")
        .expect("create the NFD fixture file");

    let (search, events) = index_tree(root.clone(), false);
    search.query("r\u{e9}sum\u{e9}");
    let event = wait_for_results(&events);

    drop(search);
    fs::remove_dir_all(&root).expect("remove fixture");

    let Some(SearchEvent::Results { items, .. }) = event else {
        panic!("the worker should publish a result for a non-empty query");
    };
    assert!(
        items
            .iter()
            .any(|item| item.name == "re\u{301}sume\u{301}.txt"),
        "an NFC query should match the NFD filename"
    );
}

#[test]
fn hidden_files_are_indexed_only_when_show_hidden_is_enabled() {
    let root = unique_fixture_root("hidden-files");
    fs::create_dir_all(&root).expect("the search fixture should be created");
    fs::write(root.join(".dotfile-needle"), b"content")
        .expect("the hidden fixture file should be written");

    let (search, events) = index_tree(root.clone(), false);
    search.query("needle");
    let event = wait_for_results(&events);
    drop(search);
    let Some(SearchEvent::Results { items, .. }) = event else {
        panic!("the worker should publish a result for a non-empty query");
    };
    assert!(
        items.is_empty(),
        "a hidden file should not match while hidden files are not shown"
    );

    let (search, events) = index_tree(root.clone(), true);
    search.query("needle");
    let event = wait_for_results(&events);
    drop(search);
    fs::remove_dir_all(&root).expect("the search fixture should be removed");
    let Some(SearchEvent::Results { items, .. }) = event else {
        panic!("the worker should publish a result for a non-empty query");
    };
    assert!(
        items.iter().any(|item| item.name == ".dotfile-needle"),
        "a visible hidden file should match once hidden files are shown"
    );
}

#[test]
fn generated_tool_content_is_pruned_without_hiding_tool_configuration() {
    let root = unique_fixture_root("tool-content");
    fs::create_dir_all(root.join(".cargo/registry")).expect("create Cargo registry fixture");
    fs::create_dir_all(root.join(".m2/repository")).expect("create Maven repository fixture");
    fs::create_dir_all(root.join("go/pkg/mod/cache")).expect("create Go module cache fixture");
    fs::create_dir_all(root.join("python/__pycache__")).expect("create Python pycache fixture");
    fs::write(root.join(".cargo/config-needle.toml"), b"[build]")
        .expect("write Cargo configuration fixture");
    fs::write(root.join(".m2/settings-needle.xml"), b"<settings />")
        .expect("write Maven configuration fixture");
    fs::write(root.join(".cargo/registry/registry-needle"), b"generated")
        .expect("write generated Cargo fixture");
    fs::write(root.join(".m2/repository/artifact-needle"), b"generated")
        .expect("write generated Maven fixture");
    fs::write(root.join("go/pkg/mod/cache/go-needle"), b"generated")
        .expect("write generated Go fixture");
    fs::write(root.join("python/__pycache__/pyc-needle"), b"generated")
        .expect("write generated pycache fixture");

    let (search, events) = index_tree(root.clone(), true);
    search.query("needle");
    let event = wait_for_results(&events);

    drop(search);
    fs::remove_dir_all(&root).expect("remove fixture");

    let Some(SearchEvent::Results { items, .. }) = event else {
        panic!("the worker should publish tool configuration results");
    };
    let names = items
        .iter()
        .map(|item| item.name.as_str())
        .collect::<Vec<_>>();
    assert!(names.contains(&"config-needle.toml"));
    assert!(names.contains(&"settings-needle.xml"));
    assert!(!names.contains(&"registry-needle"));
    assert!(!names.contains(&"artifact-needle"));
    assert!(!names.contains(&"go-needle"));
    assert!(!names.contains(&"pyc-needle"));
}

#[test]
fn index_reports_completion_before_a_query_is_entered() {
    let root = unique_fixture_root("empty-query-completion");
    fs::create_dir_all(&root).expect("the search fixture should be created");

    let (search, events) = index_tree(root.clone(), false);
    let event = events
        .recv_timeout(Duration::from_secs(2))
        .expect("index completion should be published without a query");

    drop(search);
    fs::remove_dir_all(&root).expect("the search fixture should be removed");

    assert!(matches!(
        event,
        SearchEvent::Results {
            query,
            indexing: false,
            ..
        } if query.is_empty()
    ));
}

#[test]
fn only_hits_proven_gone_are_dropped_before_they_reach_the_interface() {
    use std::os::unix::fs::PermissionsExt;

    let fixture = tempfile::tempdir().expect("search fixture");
    let root = fixture.path();
    fs::create_dir(root.join("locked")).expect("locked folder");
    for name in [
        "needle-kept.txt",
        "needle-gone.txt",
        "locked/needle-locked.txt",
    ] {
        fs::write(root.join(name), b"content").expect("search fixture file");
    }
    std::os::unix::fs::symlink(root.join("nowhere"), root.join("needle-dangling"))
        .expect("dangling link");
    let (search, events) = index_tree(root.to_path_buf(), false);
    let published = |search: &super::SearchHandle, asked: &str| {
        search.query(asked);
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        loop {
            assert!(std::time::Instant::now() < deadline, "no completed results");
            if let Ok(SearchEvent::Results {
                query,
                items,
                indexing: false,
                ..
            }) = events.recv_timeout(Duration::from_millis(100))
                && query == asked
            {
                let mut names: Vec<String> = items.into_iter().map(|item| item.name).collect();
                names.sort();
                return names;
            }
        }
    };
    assert_eq!(published(&search, "needle").len(), 4);

    fs::remove_file(root.join("needle-gone.txt")).expect("remove a hit");
    fs::set_permissions(root.join("locked"), fs::Permissions::from_mode(0o000))
        .expect("lock the folder");
    let names = published(&search, "needl");
    let _ = fs::set_permissions(root.join("locked"), fs::Permissions::from_mode(0o755));

    assert_eq!(
        names,
        ["needle-dangling", "needle-kept.txt", "needle-locked.txt"]
    );
}

#[test]
fn repeated_walker_paths_are_published_once_without_blocking_later_progress() {
    let repeated = PathBuf::from("/fixture/repeated.txt");
    let later = PathBuf::from("/fixture/later.txt");
    let over_limit = PathBuf::from("/fixture/over-limit.txt");
    let mut indexed_paths = HashSet::new();
    let mut published = Vec::new();

    for path in [&repeated, &repeated] {
        if admit_path(&mut indexed_paths, path, 2) == PathAdmission::Unique {
            published.push(path.clone());
        }
    }
    assert_eq!(published, vec![repeated.clone()]);

    assert_eq!(
        admit_path(&mut indexed_paths, &later, 2),
        PathAdmission::Unique
    );
    published.push(later.clone());
    assert_eq!(published, vec![repeated.clone(), later]);

    assert_eq!(
        admit_path(&mut indexed_paths, &repeated, 2),
        PathAdmission::Duplicate,
        "a duplicate at the unique-entry cap must not report truncation"
    );
    assert_eq!(
        admit_path(&mut indexed_paths, &over_limit, 2),
        PathAdmission::EntryLimit
    );
    assert_eq!(indexed_paths.len(), 2);
}

fn fixture_file(root: &Path, relative: impl AsRef<Path>) -> PathBuf {
    let path = root.join(relative);
    fs::create_dir_all(path.parent().expect("fixture parent")).expect("create fixture directory");
    fs::write(&path, b"fixture").expect("write fixture file");
    path
}

fn assert_fair_sibling_coverage(create_bulk_first: bool) {
    let root = unique_fixture_root(if create_bulk_first {
        "fair-bulk-first"
    } else {
        "fair-document-first"
    });
    fs::create_dir_all(&root).expect("create fixture");
    let mut expected = Vec::new();
    for sibling in 0..8 {
        let branch = root.join(format!("branch-{sibling}"));
        let create_bulk = || {
            for entry in 0..80 {
                fixture_file(&branch, format!("storage/chunk-{entry:03}.bin"));
            }
        };
        let target = || fixture_file(&branch, format!("Documents/demo/Cats/wanted-{sibling}.jpg"));
        if create_bulk_first {
            create_bulk();
            expected.push(target());
        } else {
            expected.push(target());
            create_bulk();
        }
    }

    let (search, events) =
        index_tree_with_budget(root.clone(), false, 120, 64, Duration::from_secs(10));
    search.query("wanted");
    let SearchEvent::Results {
        items, coverage, ..
    } = wait_for_results(&events).expect("results");
    drop(search);
    fs::remove_dir_all(root).expect("remove fixture");

    assert!(coverage.entry_limit);
    for target in expected {
        assert!(
            items.iter().any(|item| item.path == target),
            "every sibling should make progressive indexing progress: {}",
            target.display()
        );
    }
}

#[test]
fn bounded_index_reaches_a_deep_file_while_broad_folders_compete() {
    let root = unique_fixture_root("deep-file-with-broad-competition");
    let mut roots = Vec::new();
    for branch in 0..5 {
        let broad = root.join(format!("broad-{branch}"));
        roots.push(broad.clone());
        for child in 0..80 {
            fs::create_dir_all(broad.join(format!("child-{child:03}")))
                .expect("create broad competing directory");
        }
    }
    let pictures = root.join("Pictures");
    roots.push(pictures.clone());
    fs::create_dir_all(&pictures).expect("create Pictures fixture");
    // Keep root discovery small regardless of readdir order; this tests scheduling discovered branches.
    for position in 0..15 {
        fixture_file(
            &pictures,
            format!("screenshots/screenshot-{position:02}.png"),
        );
    }
    let target = fixture_file(&pictures, "test/dsds/le-cat.jpeg");

    let (search, events) = index_trees_with_budget(roots, false, 200, 64, Duration::from_secs(10));
    search.query("le-cat");
    let SearchEvent::Results {
        items, coverage, ..
    } = wait_for_results(&events).expect("results");
    drop(search);
    fs::remove_dir_all(root).expect("remove fixture");

    assert!(coverage.entry_limit);
    assert!(
        items.iter().any(|item| item.path == target),
        "the sparse deep path must progress before broad folders consume the budget"
    );
}

#[test]
fn bounded_index_fairly_reaches_deep_document_hits_when_bulk_is_created_first() {
    assert_fair_sibling_coverage(true);
}

#[test]
fn bounded_index_fairly_reaches_deep_document_hits_when_bulk_is_created_last() {
    assert_fair_sibling_coverage(false);
}

fn assert_resumable_slices_cross_the_scheduler_batch(create_bulk_first: bool) {
    let root = unique_fixture_root(if create_bulk_first {
        "sliced-bulk-first"
    } else {
        "sliced-marker-first"
    });
    fs::create_dir_all(&root).expect("create fixture");
    let mut expected = Vec::new();
    for sibling in 0..12 {
        let branch = root.join(format!("branch-{sibling:02}"));
        let create_bulk = || {
            for entry in 0..20 {
                fixture_file(&branch, format!("bulk/chunk-{entry:03}.bin"));
            }
        };
        let create_target = || {
            fixture_file(
                &branch,
                format!("Documents/demo/Cats/sliced-marker-{sibling:02}.jpg"),
            )
        };
        if create_bulk_first {
            create_bulk();
            expected.push(create_target());
        } else {
            expected.push(create_target());
            create_bulk();
        }
    }

    let (search, events) = index_trees_with_scheduler_budget(
        vec![root.clone()],
        false,
        400,
        64,
        Duration::from_secs(10),
        2,
        64,
    );
    search.query("sliced-marker");
    let SearchEvent::Results {
        items, coverage, ..
    } = wait_for_results(&events).expect("results");
    drop(search);
    fs::remove_dir_all(root).expect("remove fixture");

    assert!(!coverage.is_partial(), "unexpected coverage: {coverage:?}");
    for target in expected {
        assert!(
            items.iter().any(|item| item.path == target),
            "{}",
            target.display()
        );
    }
}

#[test]
fn resumable_slices_reach_deep_markers_for_both_directory_input_orders() {
    assert_resumable_slices_cross_the_scheduler_batch(true);
    assert_resumable_slices_cross_the_scheduler_batch(false);
}

#[test]
fn pending_overflow_omits_new_subtrees_but_finishes_admitted_work() {
    let root = unique_fixture_root("pending-overflow");
    for sibling in 0..12 {
        fixture_file(
            &root,
            format!("branch-{sibling:02}/queued-marker-{sibling:02}.txt"),
        );
    }

    let (search, events) = index_trees_with_scheduler_budget(
        vec![root.clone()],
        false,
        1_000,
        64,
        Duration::from_secs(10),
        2,
        3,
    );
    search.query("queued-marker");
    let SearchEvent::Results {
        items, coverage, ..
    } = wait_for_results(&events).expect("results");
    drop(search);
    fs::remove_dir_all(root).expect("remove fixture");

    assert!(coverage.directory_limit);
    assert!(!coverage.entry_limit);
    assert!(
        !items.is_empty(),
        "already admitted directories must continue after later work is omitted"
    );
    assert_eq!(
        coverage.message(),
        "Partial search — some folders were omitted"
    );
}

#[test]
fn nested_ignore_rules_are_preserved_by_fair_directory_scheduling() {
    let root = unique_fixture_root("fair-ignore");
    fixture_file(&root, "workspace/.ignore");
    fs::write(root.join("workspace/.ignore"), "ignored/\n").expect("write ignore rule");
    fixture_file(&root, "workspace/ignored/hidden-needle.txt");
    let visible = fixture_file(&root, "workspace/visible/visible-needle.txt");

    let (search, events) = index_tree(root.clone(), false);
    search.query("needle");
    let SearchEvent::Results {
        items, coverage, ..
    } = wait_for_results(&events).expect("results");
    drop(search);
    fs::remove_dir_all(root).expect("remove fixture");

    assert!(!coverage.is_partial());
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].path, visible);
}

#[test]
fn folder_path_search_offers_only_folders_below_the_root() {
    let root = unique_fixture_root("folder-paths");
    fixture_file(&root, "reports/report-2024.txt");
    fixture_file(&root, "archive/reports-old/summary.txt");
    fixture_file(&root, "report.txt");

    let (search, events) = index_folder_paths(
        root.clone(),
        false,
        crate::services::path_match::Frecency::default(),
        RefusedFolders::default(),
        SearchLimits::default(),
    );
    search.query("rep");
    let SearchEvent::Results { items, .. } = wait_for_results(&events).expect("results");
    drop(search);
    fs::remove_dir_all(&root).expect("remove fixture");

    let mut paths: Vec<_> = items.into_iter().map(|item| item.path).collect();
    paths.sort();
    assert_eq!(
        paths,
        [root.join("archive/reports-old"), root.join("reports")]
    );
}

fn folder_hits(
    root: &Path,
    query: &str,
    visited: &[&str],
    refused: RefusedFolders,
) -> Vec<PathBuf> {
    let frecency = crate::services::path_match::Frecency::within(
        root,
        visited.iter().map(|folder| (root.join(folder), 100.0)),
    );
    let (search, events) = index_folder_paths(
        root.to_path_buf(),
        false,
        frecency,
        refused,
        SearchLimits::default(),
    );
    search.query(query);
    let SearchEvent::Results { items, .. } = wait_for_results(&events).expect("results");
    items.into_iter().map(|item| item.path).collect()
}

#[test]
fn folder_path_search_leads_with_a_folder_the_query_names_outright() {
    let root = unique_fixture_root("folder-exact");
    for folder in [
        "Archive",
        "Projects/Archive",
        "Projects/archive-tool",
        "Deep/x/Archive",
        "Deep/x/archive-tool",
    ] {
        fs::create_dir_all(root.join(folder)).expect("fixture folder");
    }

    for (base, visited, first) in [
        ("", "Projects/archive-tool", "Archive"),
        ("", "Projects/Archive", "Archive"),
        ("Deep", "x/archive-tool", "Deep/x/Archive"),
    ] {
        let hits = folder_hits(
            &root.join(base),
            "Archive",
            &[visited],
            RefusedFolders::default(),
        );
        assert_eq!(hits.first(), Some(&root.join(first)), "visited {visited}");
    }
    let hits = folder_hits(
        &root,
        "projects/archive",
        &["Deep/x/Archive"],
        RefusedFolders::default(),
    );
    assert_eq!(hits.first(), Some(&root.join("Projects/Archive")));
    fs::remove_dir_all(&root).expect("remove fixture");
}

#[test]
fn folder_path_search_skips_refused_folders_before_the_result_limit() {
    let root = unique_fixture_root("folder-refused");
    for index in 0..150 {
        fs::create_dir_all(root.join(format!("photos/photos-{index:03}"))).expect("sent folder");
    }
    let valid: Vec<_> = (0..5)
        .map(|index| root.join(format!("zarchive/old-photos-{index}")))
        .collect();
    for folder in &valid {
        fs::create_dir_all(folder).expect("destination folder");
    }

    let refused = RefusedFolders {
        trees: vec![root.join("photos")],
        folder: Some(root.clone()),
    };
    let mut hits = folder_hits(&root, "photos", &[], refused);
    fs::remove_dir_all(&root).expect("remove fixture");

    hits.sort();
    assert_eq!(hits, valid);
}

fn unique_fixture_root(label: &str) -> PathBuf {
    let unique = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .expect("the system clock should be after the Unix epoch")
        .as_nanos();
    std::env::temp_dir().join(format!("strata-search-{label}-{unique}"))
}

fn wait_for_results(receiver: &std::sync::mpsc::Receiver<SearchEvent>) -> Option<SearchEvent> {
    let mut latest = None;
    for _ in 0..40 {
        match receiver.recv_timeout(Duration::from_millis(100)) {
            Ok(event) => latest = Some(event),
            Err(_) if latest.is_some() => break,
            Err(_) => continue,
        }
    }
    latest
}

#[test]
fn index_reports_truncated_once_the_entry_budget_is_exceeded() {
    let root = unique_fixture_root("entry-budget");
    fs::create_dir_all(&root).expect("the search fixture should be created");
    for index in 0..5 {
        fs::write(root.join(format!("file-{index}.txt")), b"content")
            .expect("the search fixture file should be written");
    }

    let (search, events) =
        index_tree_with_budget(root.clone(), false, 2, 64, Duration::from_secs(10));
    search.query("file");
    let event = wait_for_results(&events);

    drop(search);
    fs::remove_dir_all(&root).expect("the search fixture should be removed");

    let Some(SearchEvent::Results {
        coverage, items, ..
    }) = event
    else {
        panic!("the worker should publish a result for a non-empty query");
    };
    assert_eq!(
        coverage,
        super::SearchCoverage {
            entry_limit: true,
            ..Default::default()
        }
    );
    assert!(
        items.len() <= 2,
        "the index should stop growing once the entry budget is reached"
    );
}

#[test]
fn limit_stops_point_to_the_search_limit_settings() {
    let settings_pointer = "Raise the limits in Settings → General → Search & filtering.";
    for coverage in [
        super::SearchCoverage {
            time_limit: true,
            ..Default::default()
        },
        super::SearchCoverage {
            entry_limit: true,
            unreadable: true,
            ..Default::default()
        },
    ] {
        let message = coverage.message();
        assert!(message.starts_with("Partial search — "), "{message}");
        assert!(message.ends_with(settings_pointer), "{message}");
    }
    let unreadable = super::SearchCoverage {
        unreadable: true,
        depth_limit: true,
        ..Default::default()
    }
    .message();
    assert!(!unreadable.contains(settings_pointer), "{unreadable}");
}

#[test]
fn each_limit_keys_its_own_shared_index_and_none_lifts_the_cap() {
    let root = unique_fixture_root("limits");
    fs::create_dir_all(&root).expect("the search fixture should be created");
    for index in 0..5 {
        fs::write(root.join(format!("file-{index}.txt")), b"content")
            .expect("the search fixture file should be written");
    }
    let capped = SearchLimits {
        max_entries: Some(2),
        ..SearchLimits::default()
    };
    let uncapped = SearchLimits {
        time_budget: None,
        max_entries: None,
    };
    let (limited, limited_events) =
        index_trees_with_exclusions(vec![root.clone()], false, Vec::new(), capped);
    let (unlimited, unlimited_events) =
        index_trees_with_exclusions(vec![root.clone()], false, Vec::new(), uncapped);
    let (same_limits, _) =
        index_trees_with_exclusions(vec![root.clone()], false, Vec::new(), capped);
    assert!(!limited.shares_index_with(&unlimited));
    assert!(limited.shares_index_with(&same_limits));
    limited.query("file");
    unlimited.query("file");
    let limited_result = wait_for_results(&limited_events);
    let unlimited_result = wait_for_results(&unlimited_events);

    drop((limited, unlimited, same_limits));
    fs::remove_dir_all(&root).expect("the search fixture should be removed");

    let Some(SearchEvent::Results {
        coverage, items, ..
    }) = limited_result
    else {
        panic!("the capped worker should publish a result");
    };
    assert!(coverage.entry_limit);
    assert!(items.len() <= 2);
    let Some(SearchEvent::Results {
        coverage, items, ..
    }) = unlimited_result
    else {
        panic!("the uncapped worker should publish a result");
    };
    assert_eq!(coverage, super::SearchCoverage::default());
    assert_eq!(items.len(), 5);
}

#[test]
fn index_reports_truncated_once_the_time_budget_is_exceeded() {
    let root = unique_fixture_root("time-budget");
    fs::create_dir_all(&root).expect("the search fixture should be created");
    fs::write(root.join("needle.txt"), b"content")
        .expect("the search fixture file should be written");
    fs::write(root.join("second.txt"), b"content")
        .expect("the search fixture file should be written");

    let (search, events) =
        index_tree_with_budget(root.clone(), false, usize::MAX, 64, Duration::from_nanos(1));
    search.query("needle");
    let event = wait_for_results(&events);

    drop(search);
    fs::remove_dir_all(&root).expect("the search fixture should be removed");

    let Some(SearchEvent::Results { coverage, .. }) = event else {
        panic!("the worker should publish a result for a non-empty query");
    };
    assert_eq!(
        coverage,
        super::SearchCoverage {
            time_limit: true,
            ..Default::default()
        }
    );
}

#[test]
fn index_does_not_descend_past_the_depth_budget() {
    let root = unique_fixture_root("depth-budget");
    fs::create_dir_all(root.join("nested")).expect("the search fixture should be created");
    fs::write(root.join("shallow-needle.txt"), b"content")
        .expect("the shallow fixture file should be written");
    fs::write(root.join("nested/deep-needle.txt"), b"content")
        .expect("the deep fixture file should be written");

    let (search, events) =
        index_tree_with_budget(root.clone(), false, usize::MAX, 1, Duration::from_secs(10));
    search.query("needle");
    let event = wait_for_results(&events);

    drop(search);
    fs::remove_dir_all(&root).expect("the search fixture should be removed");

    let Some(SearchEvent::Results {
        items, coverage, ..
    }) = event
    else {
        panic!("the worker should publish a result for a non-empty query");
    };
    assert!(
        items.iter().any(|item| item.name == "shallow-needle.txt"),
        "entries within the depth budget should still be indexed"
    );
    assert!(
        items.iter().all(|item| item.name != "deep-needle.txt"),
        "entries past the depth budget should not be indexed"
    );
    assert_eq!(
        coverage,
        super::SearchCoverage {
            depth_limit: true,
            ..Default::default()
        }
    );
}

#[test]
fn index_reports_truncated_when_the_walker_discards_an_inaccessible_directory() {
    use std::os::unix::fs::PermissionsExt;

    for (label, through_alias, fenced) in [
        ("unreadable", false, false),
        ("changed by an operation", false, true),
        ("changed by an operation under its real name", true, true),
    ] {
        let fixture = unique_fixture_root("inaccessible");
        let real = fixture.join("real");
        fs::create_dir_all(real.join("blocked")).expect("the search fixture should be created");
        fs::create_dir_all(real.join("visible")).expect("the search fixture should be created");
        fs::write(real.join("visible/needle.txt"), b"content")
            .expect("the search fixture file should be written");
        fs::write(real.join("blocked/needle-blocked.txt"), b"content")
            .expect("the search fixture file should be written");
        std::os::unix::fs::symlink(&real, fixture.join("alias")).expect("the alias");
        let root = if through_alias {
            fixture.join("alias")
        } else {
            real.clone()
        };
        let operation = crate::services::file_activity::begin(
            crate::services::file_activity::OperationScope::default(),
        );
        let fenced_name = if through_alias {
            real.canonicalize()
                .expect("the real folder")
                .join("blocked")
        } else {
            real.join("blocked")
        };
        let fence = fenced.then(|| operation.fence([fenced_name]));
        if !fenced {
            fs::set_permissions(real.join("blocked"), fs::Permissions::from_mode(0o000))
                .expect("the fixture directory's permissions should be restrictable");
        }
        let blocked = fenced || fs::read_dir(real.join("blocked")).is_err();

        let (search, events) =
            index_tree_with_budget(root.clone(), false, usize::MAX, 64, Duration::from_secs(10));
        drop(fence);
        search.query("needle");
        let event = wait_for_results(&events);

        drop(search);
        let _ = fs::set_permissions(real.join("blocked"), fs::Permissions::from_mode(0o755));
        fs::remove_dir_all(&fixture).expect("the search fixture should be removed");

        let Some(SearchEvent::Results {
            items, coverage, ..
        }) = event
        else {
            panic!("the worker should publish a result for a non-empty query: {label}");
        };
        let names: Vec<&str> = items.iter().map(|item| item.name.as_str()).collect();
        assert!(
            names.contains(&"needle.txt"),
            "entries outside the inaccessible directory should still be indexed: {label}"
        );
        if blocked {
            assert!(!names.contains(&"needle-blocked.txt"), "{label}");
            assert_eq!(
                coverage,
                super::SearchCoverage {
                    unreadable: true,
                    ..Default::default()
                },
                "{label}"
            );
            assert_eq!(
                coverage.message(),
                "Partial search — some folders could not be read"
            );
        }
    }
}

#[test]
fn excluded_nested_roots_leave_scheduler_capacity_for_visible_roots() {
    let fixture = tempfile::tempdir().expect("search fixture");
    let excluded = fixture.path().join("private-build/nested");
    let visible = fixture.path().join("visible");
    for root in [&excluded, &visible] {
        fs::create_dir_all(root).expect("search root");
        fs::write(root.join("needle.txt"), "fixture").expect("search file");
    }
    let (search, events) = super::index_trees_with_scheduler_budget_and_exclusions(
        vec![excluded, visible.clone()],
        false,
        super::TraversalBudget {
            max_entries: 1,
            max_depth: 64,
            time_budget: Duration::from_secs(10),
            initial_directory_batch: 1,
            max_pending_directories: 1,
        },
        super::SearchExclusions::from_strings(&["private-build".into()]),
    );
    search.query("needle");
    let Some(SearchEvent::Results {
        items, coverage, ..
    }) = wait_for_results(&events)
    else {
        panic!("expected completed search");
    };
    assert_eq!(
        items.iter().map(|item| &item.path).collect::<Vec<_>>(),
        vec![&visible.join("needle.txt")]
    );
    assert!(
        !coverage.is_partial(),
        "excluded roots must not consume traversal capacity"
    );
}

#[test]
fn index_excludes_configured_folder_names() {
    let root = unique_fixture_root("excluded-folder-name");
    let venv_dir = root.join("project/private-build");
    let nested_venv_dir = root.join("project/sub/PRIVATE-BUILD");
    let src_dir = root.join("project/src");
    fs::create_dir_all(&venv_dir).expect("create fixture venv");
    fs::create_dir_all(&nested_venv_dir).expect("create fixture nested venv");
    fs::create_dir_all(&src_dir).expect("create fixture src");

    fs::write(venv_dir.join("lib.py"), b"excluded").expect("write venv file");
    fs::write(nested_venv_dir.join("lib.py"), b"excluded").expect("write nested venv file");
    fs::write(src_dir.join("main.py"), b"included").expect("write src file");

    let (search, events) = index_trees_with_budget_and_exclusions(
        vec![root.clone()],
        true,
        usize::MAX,
        64,
        Duration::from_secs(10),
        vec!["private-build".to_string()],
    );
    search.query("lib.py");
    let event = wait_for_results(&events);

    search.query("main.py");
    let main_event = wait_for_results(&events);

    drop(search);
    fs::remove_dir_all(&root).expect("remove fixture");

    let Some(SearchEvent::Results { items, .. }) = event else {
        panic!("expected search event");
    };
    assert!(
        items.is_empty(),
        "files inside custom excluded folders should not be indexed, found: {items:?}"
    );

    let Some(SearchEvent::Results {
        items: main_items, ..
    }) = main_event
    else {
        panic!("expected search event for main");
    };
    assert!(
        main_items.iter().any(|item| item.name == "main.py"),
        "files outside excluded folders must be indexed"
    );
}

#[test]
fn index_excludes_configured_specific_directory() {
    let root = unique_fixture_root("excluded-directory");
    let excluded_dir = root.join("build");
    let included_dir = root.join("nested/build");
    fs::create_dir_all(&excluded_dir).expect("create excluded dir");
    fs::create_dir_all(&included_dir).expect("create included dir");

    fs::write(excluded_dir.join("target.txt"), b"excluded").expect("write file");
    fs::write(included_dir.join("target.txt"), b"included").expect("write file");

    let (search, events) = index_trees_with_budget_and_exclusions(
        vec![root.clone()],
        false,
        usize::MAX,
        64,
        Duration::from_secs(10),
        vec![excluded_dir.to_string_lossy().to_string()],
    );
    search.query("target.txt");
    let event = wait_for_results(&events);

    drop(search);
    fs::remove_dir_all(&root).expect("remove fixture");

    let Some(SearchEvent::Results { items, .. }) = event else {
        panic!("expected search event");
    };
    assert_eq!(
        items.len(),
        1,
        "only the file in the non-excluded build directory should match"
    );
    assert_eq!(items[0].path, included_dir.join("target.txt"));
}

#[test]
fn index_preserves_sibling_directories_when_one_is_excluded() {
    let root = unique_fixture_root("excluded-sibling-preservation");
    let parent = root.join("parent");
    let excluded_child = parent.join("excluded_child");
    let sibling_child = parent.join("sibling_child");
    fs::create_dir_all(&excluded_child).expect("create excluded child");
    fs::create_dir_all(&sibling_child).expect("create sibling child");

    fs::write(excluded_child.join("target.txt"), b"excluded").expect("write file");
    fs::write(sibling_child.join("target.txt"), b"included").expect("write file");

    let (search, events) = index_trees_with_budget_and_exclusions(
        vec![root.clone()],
        false,
        usize::MAX,
        64,
        Duration::from_secs(10),
        vec![excluded_child.to_string_lossy().to_string()],
    );
    search.query("target.txt");
    let event = wait_for_results(&events);

    drop(search);
    fs::remove_dir_all(&root).expect("remove fixture");

    let Some(SearchEvent::Results { items, .. }) = event else {
        panic!("expected search event");
    };
    assert_eq!(
        items.len(),
        1,
        "sibling directory work must not be dropped when one sibling is excluded"
    );
    assert_eq!(items[0].path, sibling_child.join("target.txt"));
}

#[test]
fn index_tolerates_glob_metacharacters_in_exclusions() {
    let root = unique_fixture_root("glob-metachars");
    let weird_dir = root.join("project/[build]");
    let venv_dir = root.join("project/.venv");
    let src_dir = root.join("project/src");
    fs::create_dir_all(&weird_dir).expect("create weird dir");
    fs::create_dir_all(&venv_dir).expect("create venv dir");
    fs::create_dir_all(&src_dir).expect("create src dir");

    fs::write(weird_dir.join("weird.txt"), b"excluded").expect("write weird file");
    fs::write(venv_dir.join("venv.txt"), b"venv excluded").expect("write venv file");
    fs::write(src_dir.join("main.txt"), b"main included").expect("write main file");

    let (search, events) = index_trees_with_budget_and_exclusions(
        vec![root.clone()],
        true,
        usize::MAX,
        64,
        Duration::from_secs(10),
        vec!["[build]".to_string()],
    );
    search.query("main.txt");
    let main_event = wait_for_results(&events);

    search.query("weird.txt");
    let weird_event = wait_for_results(&events);

    search.query("venv.txt");
    let venv_event = wait_for_results(&events);

    drop(search);
    fs::remove_dir_all(&root).expect("remove fixture");

    let Some(SearchEvent::Results {
        items: main_items, ..
    }) = main_event
    else {
        panic!("expected main event");
    };
    assert!(!main_items.is_empty(), "main file should be found");

    let Some(SearchEvent::Results {
        items: weird_items, ..
    }) = weird_event
    else {
        panic!("expected weird event");
    };
    assert!(
        weird_items.is_empty(),
        "folder with glob brackets must be properly excluded"
    );

    let Some(SearchEvent::Results {
        items: venv_items, ..
    }) = venv_event
    else {
        panic!("expected venv event");
    };
    assert!(
        venv_items.is_empty(),
        "built-in .venv prune must still work even when user exclusion has unescaped glob brackets"
    );
}
