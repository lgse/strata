// SPDX-License-Identifier: MIT

use std::collections::BTreeMap;
use std::fs;
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use strata_core::model::Location;
use strata_plugin_ir::{
    AnnotationMatcher, AnnotationTone, ColumnAlign, ColumnCell, ColumnDeclaration, ColumnSortDir,
    DirectoryAnnotation, HeaderBadge, ItemAnnotation, ItemBadge, ItemBadgeStyle, PluginDescriptor,
    PluginHealth, PluginKind, PluginManifest, PluginMetrics, PluginSource,
};

use super::cache::{AnnotationCache, AnnotationStore, CacheLookup, CachedAnnotation};
use super::compose::{
    MAX_COMPOSED_A11Y_BYTES, PluginAnnotationInput, compose_directory_annotations, plugin_column_id,
};
use super::git_scope::{build_scope_watch_spec, resolve_git_scope, resolve_watch_root_path};
use super::probe::{
    collect_present_watch_paths, find_ancestor_scope_root, matches_excluded_prefix,
};

fn create_full_git_dir(dir: &Path) {
    fs::create_dir_all(dir.join("objects")).expect("mkdir objects");
    fs::create_dir_all(dir.join("refs/heads")).expect("mkdir refs/heads");
    fs::write(dir.join("HEAD"), "ref: refs/heads/main\n").expect("write HEAD");
    fs::write(
        dir.join("config"),
        "[core]\n\trepositoryformatversion = 0\n",
    )
    .expect("write config");
}

fn manifest_with_annotations(
    id: &str,
    name: &str,
    priority: i32,
    columns: Vec<ColumnDeclaration>,
) -> PluginManifest {
    PluginManifest {
        id: id.to_owned(),
        name: name.to_owned(),
        version: "1.0.0".to_owned(),
        api_version: 2,
        default_enabled: false,
        description: String::new(),
        entry: "init.luau".to_owned(),
        kinds: vec![PluginKind::Annotations],
        capabilities: Vec::new(),
        preview: None,
        annotations: Some(AnnotationMatcher {
            priority,
            ancestor_markers: Vec::new(),
            child_markers: Vec::new(),
            watch_root_paths: Vec::new(),
            exclude_paths_setting: None,
            columns,
        }),
        process: None,
        sidebar: None,
        unix_http: None,
        defaults: serde_json::Map::new(),
        settings_schema: Vec::new(),
    }
}

fn col_decl(id: &str, title: &str) -> ColumnDeclaration {
    ColumnDeclaration {
        id: id.to_owned(),
        title: title.to_owned(),
        width: 110,
        min_width: 60,
        align: ColumnAlign::Start,
        sortable: true,
        default_sort_dir: ColumnSortDir::Desc,
        default_sort_rank: Some(20.0),
        auto_show: true,
        default_after: Some("name".to_owned()),
    }
}

#[test]
fn git_scope_resolves_standard_repo_and_builds_watch_spec() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let repo = tmp.path().join("repo");
    create_full_git_dir(&repo.join(".git"));
    let repo_canon = fs::canonicalize(&repo).expect("canon repo");

    let resolved = resolve_git_scope(&repo_canon).expect("standard repo resolves");
    assert_eq!(resolved.gitdir, repo_canon.join(".git"));
    assert_eq!(resolved.commondir, repo_canon.join(".git"));
    assert!(resolved.extra_ro_binds.is_empty());
    assert!(resolved.host_env.is_empty());

    let watch_paths = vec![
        ".git/HEAD".to_owned(),
        ".git/index".to_owned(),
        ".git/packed-refs".to_owned(),
        ".git/refs/heads".to_owned(),
    ];
    let spec = build_scope_watch_spec(&repo_canon, Some(&resolved), &watch_paths);
    assert_eq!(spec.non_recursive_dirs, vec![repo_canon.join(".git")]);
    assert_eq!(
        spec.recursive_dirs,
        vec![repo_canon.join(".git/refs/heads")]
    );
    assert_eq!(spec.max_recursive_dirs, 256);
    assert!(spec.match_paths.contains(&repo_canon.join(".git/HEAD")));
    assert!(spec.match_paths.contains(&repo_canon.join(".git/index")));
}

#[test]
fn git_scope_resolves_worktree_commondir_and_watch_path_mapping() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let main_repo = tmp.path().join("main");
    let main_git = main_repo.join(".git");
    create_full_git_dir(&main_git);
    fs::write(main_git.join("packed-refs"), "# pack-refs\n").expect("write packed-refs");
    // Main repo is mid-merge, linked worktree is NOT.
    fs::write(main_git.join("MERGE_HEAD"), "deadbeef\n").expect("write main MERGE_HEAD");

    let wt_gitdir = main_git.join("worktrees/feat-ann");
    fs::create_dir_all(&wt_gitdir).expect("mkdir wt gitdir");
    fs::write(wt_gitdir.join("HEAD"), "ref: refs/heads/feat\n").expect("write wt HEAD");
    fs::write(wt_gitdir.join("commondir"), "../..\n").expect("write commondir");

    let wt_root = tmp.path().join("wt-checkout");
    fs::create_dir_all(&wt_root).expect("mkdir wt root");
    fs::write(
        wt_root.join(".git"),
        format!("gitdir: {}\n", wt_gitdir.display()),
    )
    .expect("write wt .git");

    let wt_canon = fs::canonicalize(&wt_root).expect("canon wt");
    let main_git_canon = fs::canonicalize(&main_git).expect("canon main git");
    let wt_gitdir_canon = fs::canonicalize(&wt_gitdir).expect("canon wt gitdir");

    let resolved = resolve_git_scope(&wt_canon).expect("worktree resolves");
    assert_eq!(resolved.gitdir, wt_gitdir_canon);
    assert_eq!(resolved.commondir, main_git_canon);
    assert_eq!(
        resolved.extra_ro_binds,
        vec![(main_git_canon.clone(), PathBuf::from("/git-common"))]
    );
    assert!(resolved.host_env.contains(&(
        "GIT_DIR".to_owned(),
        "/git-common/worktrees/feat-ann".to_owned()
    )));
    assert!(
        resolved
            .host_env
            .contains(&("GIT_WORK_TREE".to_owned(), "/workspace".to_owned()))
    );
    assert!(
        !resolved.host_env.iter().any(|(k, _)| k == "GIT_COMMON_DIR"),
        "Case 1 worktree should not need GIT_COMMON_DIR"
    );

    // Worktree-local paths resolve on gitdir; shared packed-refs & refs/heads fall back to commondir.
    assert_eq!(
        resolve_watch_root_path(&wt_canon, Some(&resolved), ".git/HEAD"),
        Some(wt_gitdir_canon.join("HEAD"))
    );
    // MERGE_HEAD in main repo must NOT leak into worktree's resolution!
    assert_eq!(
        resolve_watch_root_path(&wt_canon, Some(&resolved), ".git/MERGE_HEAD"),
        Some(wt_gitdir_canon.join("MERGE_HEAD"))
    );
    assert_eq!(
        resolve_watch_root_path(&wt_canon, Some(&resolved), ".git/packed-refs"),
        Some(main_git_canon.join("packed-refs"))
    );
    assert_eq!(
        resolve_watch_root_path(&wt_canon, Some(&resolved), ".git/refs/heads"),
        Some(main_git_canon.join("refs/heads"))
    );

    let spec = build_scope_watch_spec(
        &wt_canon,
        Some(&resolved),
        &[
            ".git/HEAD".to_owned(),
            ".git/MERGE_HEAD".to_owned(),
            ".git/packed-refs".to_owned(),
            ".git/refs/heads".to_owned(),
        ],
    );
    assert_eq!(
        spec.non_recursive_dirs,
        vec![wt_gitdir_canon.clone(), main_git_canon.clone()]
    );
    assert_eq!(spec.recursive_dirs, vec![main_git_canon.join("refs/heads")]);
    assert!(
        spec.match_paths
            .contains(&wt_gitdir_canon.join("MERGE_HEAD"))
    );
    assert!(
        spec.match_paths
            .contains(&main_git_canon.join("packed-refs"))
    );
}

#[test]
fn git_scope_resolves_external_gitdir_case2_and_standalone_submodule() {
    let tmp = tempfile::tempdir().expect("tempdir");

    // Case 2: external gitdir outside common_canon.
    let common = tmp.path().join("common-git");
    create_full_git_dir(&common);
    let ext_gitdir = tmp.path().join("external-gitdir");
    fs::create_dir_all(&ext_gitdir).expect("mkdir ext gitdir");
    fs::write(ext_gitdir.join("HEAD"), "ref: refs/heads/main\n").expect("write HEAD");
    fs::write(ext_gitdir.join("commondir"), "../common-git\n").expect("write commondir");
    let checkout = tmp.path().join("checkout");
    fs::create_dir_all(&checkout).expect("mkdir checkout");
    fs::write(
        checkout.join(".git"),
        format!("gitdir: {}\n", ext_gitdir.display()),
    )
    .expect("write .git");

    let resolved = resolve_git_scope(&fs::canonicalize(&checkout).unwrap()).expect("case 2");
    assert_eq!(resolved.extra_ro_binds.len(), 2);
    assert!(
        resolved
            .host_env
            .contains(&("GIT_DIR".to_owned(), "/gitdir".to_owned()))
    );
    assert!(
        resolved
            .host_env
            .contains(&("GIT_COMMON_DIR".to_owned(), "/git-common".to_owned()))
    );

    // Standalone submodule (no commondir file).
    let sub_gitdir = tmp.path().join("main/.git/modules/sub");
    create_full_git_dir(&sub_gitdir);
    let sub_checkout = tmp.path().join("sub-work");
    fs::create_dir_all(&sub_checkout).expect("mkdir sub-work");
    fs::write(
        sub_checkout.join(".git"),
        format!("gitdir: {}\n", sub_gitdir.display()),
    )
    .expect("write sub .git");

    let sub_resolved =
        resolve_git_scope(&fs::canonicalize(&sub_checkout).unwrap()).expect("standalone submodule");
    assert_eq!(sub_resolved.extra_ro_binds.len(), 1);
    assert_eq!(sub_resolved.extra_ro_binds[0].1, PathBuf::from("/gitdir"));
    assert!(
        !sub_resolved
            .host_env
            .iter()
            .any(|(k, _)| k == "GIT_COMMON_DIR")
    );
}

#[test]
fn git_scope_rejects_malicious_symlinks_denied_roots_partial_commondir_and_bad_subpaths() {
    let tmp = tempfile::tempdir().expect("tempdir");

    // 1. Malicious symlink .git -> real gitdir (must fail O_NOFOLLOW) and must NOT be watched/probed.
    let target_git = tmp.path().join("real-git");
    create_full_git_dir(&target_git);
    let sym_repo = tmp.path().join("sym-repo");
    fs::create_dir_all(&sym_repo).expect("mkdir sym-repo");
    symlink(&target_git, sym_repo.join(".git")).expect("symlink .git");
    let sym_repo_canon = fs::canonicalize(&sym_repo).unwrap();
    let sym_git_scope = resolve_git_scope(&sym_repo_canon);
    assert!(sym_git_scope.is_none(), "symlink .git must be rejected");

    let git_watch_paths = vec![
        ".git".to_owned(),
        ".git/HEAD".to_owned(),
        ".git/index".to_owned(),
        ".git/refs/heads".to_owned(),
    ];
    let sym_spec =
        build_scope_watch_spec(&sym_repo_canon, sym_git_scope.as_ref(), &git_watch_paths);
    assert!(
        sym_spec.non_recursive_dirs.is_empty()
            && sym_spec.recursive_dirs.is_empty()
            && sym_spec.match_paths.is_empty(),
        "rejected symlink .git must produce zero watches or match_paths"
    );
    let mut git_manifest = manifest_with_annotations("test.git", "Git", 10, Vec::new());
    git_manifest.annotations.as_mut().unwrap().watch_root_paths = git_watch_paths;
    let git_desc = PluginDescriptor {
        manifest: git_manifest,
        source: PluginSource::User,
        dir: sym_repo_canon.clone(),
        health: PluginHealth::Active,
        metrics: PluginMetrics::default(),
        settings: serde_json::Map::new(),
        enabled: true,
        override_builtin: false,
    };
    assert!(
        collect_present_watch_paths(&git_desc, Some(&sym_repo_canon), sym_git_scope.as_ref())
            .is_empty(),
        "rejected symlink .git must not report present_watch_paths"
    );

    // 2. Malicious symlink commondir inside gitdir.
    let fake_commondir_target = tmp.path().join("commondir-target.txt");
    fs::write(
        &fake_commondir_target,
        format!("{}\n", target_git.display()),
    )
    .expect("write target");
    let sym_cd_gitdir = tmp.path().join("sym-cd-gitdir");
    fs::create_dir_all(&sym_cd_gitdir).expect("mkdir sym-cd-gitdir");
    fs::write(sym_cd_gitdir.join("HEAD"), "ref: refs/heads/main\n").expect("write HEAD");
    symlink(&fake_commondir_target, sym_cd_gitdir.join("commondir")).expect("symlink commondir");
    let sym_cd_repo = tmp.path().join("sym-cd-repo");
    fs::create_dir_all(&sym_cd_repo).expect("mkdir sym-cd-repo");
    fs::write(
        sym_cd_repo.join(".git"),
        format!("gitdir: {}\n", sym_cd_gitdir.display()),
    )
    .expect("write .git");
    assert!(
        resolve_git_scope(&fs::canonicalize(&sym_cd_repo).unwrap()).is_none(),
        "symlink commondir must be rejected"
    );

    // 3. Denied roots: /etc, /tmp, and $HOME.
    for denied in ["/etc", "/tmp"] {
        let r = tmp
            .path()
            .join(format!("denied-{}", denied.trim_start_matches('/')));
        fs::create_dir_all(&r).expect("mkdir");
        fs::write(r.join(".git"), format!("gitdir: {denied}\n")).expect("write .git");
        assert!(
            resolve_git_scope(&fs::canonicalize(&r).unwrap()).is_none(),
            "denied root {denied} must be rejected"
        );
    }
    if let Some(home) = std::env::var_os("HOME") {
        let r = tmp.path().join("denied-home");
        fs::create_dir_all(&r).expect("mkdir");
        fs::write(
            r.join(".git"),
            format!("gitdir: {}\n", PathBuf::from(home).display()),
        )
        .expect("write .git");
        assert!(
            resolve_git_scope(&fs::canonicalize(&r).unwrap()).is_none(),
            "$HOME must be rejected"
        );
    }

    // 4. Partial commondir (only HEAD + config, missing objects/ and refs/) must be rejected!
    let partial_common = tmp.path().join("partial-common");
    fs::create_dir_all(&partial_common).expect("mkdir partial");
    fs::write(partial_common.join("HEAD"), "ref: refs/heads/main\n").expect("write HEAD");
    fs::write(partial_common.join("config"), "[core]\n").expect("write config");
    let wt_partial_gitdir = tmp.path().join("wt-partial-gitdir");
    fs::create_dir_all(&wt_partial_gitdir).expect("mkdir wt partial");
    fs::write(wt_partial_gitdir.join("HEAD"), "ref: refs/heads/main\n").expect("write HEAD");
    fs::write(wt_partial_gitdir.join("commondir"), "../partial-common\n").expect("write commondir");
    let wt_partial_repo = tmp.path().join("wt-partial-repo");
    fs::create_dir_all(&wt_partial_repo).expect("mkdir");
    fs::write(
        wt_partial_repo.join(".git"),
        format!("gitdir: {}\n", wt_partial_gitdir.display()),
    )
    .expect("write .git");
    assert!(
        resolve_git_scope(&fs::canonicalize(&wt_partial_repo).unwrap()).is_none(),
        "partial commondir lacking objects/ or refs/ must be rejected"
    );

    // 5. Arbitrary non-worktrees/ non-modules/ subdir under common_canon must be rejected!
    let common = tmp.path().join("good-common");
    create_full_git_dir(&common);
    let evil_sub = common.join("evil/nested");
    fs::create_dir_all(&evil_sub).expect("mkdir evil");
    fs::write(evil_sub.join("HEAD"), "ref: refs/heads/main\n").expect("write HEAD");
    fs::write(evil_sub.join("commondir"), "../..\n").expect("write commondir");
    let evil_repo = tmp.path().join("evil-sub-repo");
    fs::create_dir_all(&evil_repo).expect("mkdir");
    fs::write(
        evil_repo.join(".git"),
        format!("gitdir: {}\n", evil_sub.display()),
    )
    .expect("write .git");
    assert!(
        resolve_git_scope(&fs::canonicalize(&evil_repo).unwrap()).is_none(),
        "subdir outside worktrees/ or modules/ under common_canon must be rejected"
    );

    // 6. NUL byte & oversized > 4096 bytes .git file.
    let nul_repo = tmp.path().join("nul-repo");
    fs::create_dir_all(&nul_repo).expect("mkdir");
    fs::write(nul_repo.join(".git"), b"gitdir: /tmp/foo\0bar\n").expect("write nul .git");
    assert!(resolve_git_scope(&fs::canonicalize(&nul_repo).unwrap()).is_none());

    let big_repo = tmp.path().join("big-repo");
    fs::create_dir_all(&big_repo).expect("mkdir");
    let mut oversized = format!("gitdir: {}", target_git.display());
    oversized.push_str(&" ".repeat(4100));
    fs::write(big_repo.join(".git"), oversized).expect("write oversized .git");
    assert!(resolve_git_scope(&fs::canonicalize(&big_repo).unwrap()).is_none());
}

#[test]
fn compose_enforces_priority_precedence_dimming_or_caps_and_a11y_limits() {
    let high = manifest_with_annotations(
        "acme.high",
        "High",
        100,
        vec![
            col_decl("c1", "H1"),
            col_decl("c2", "H2"),
            col_decl("c3", "H3"),
            col_decl("c4", "H4"),
            col_decl("c5", "H5-exceeds-per-plugin-cap"),
        ],
    );
    let mid = manifest_with_annotations(
        "acme.mid",
        "Mid",
        50,
        vec![
            col_decl("m1", "M1"),
            col_decl("m2", "M2"),
            col_decl("m3", "M3"),
            col_decl("m4", "M4"),
        ],
    );
    let neg = manifest_with_annotations(
        "acme.neg",
        "Neg",
        -10,
        vec![col_decl("n1", "N1-exceeds-global-cap")],
    );
    let inactive = manifest_with_annotations(
        "acme.inactive",
        "Inactive",
        200,
        vec![col_decl("i1", "I1-suppressed")],
    );

    let mut high_items = BTreeMap::new();
    high_items.insert(
        "a.rs".to_owned(),
        ItemAnnotation {
            badge: Some(ItemBadge {
                tone: AnnotationTone::Danger,
                color: Some("#ff5555".to_owned()),
                style: ItemBadgeStyle::Icon,
                icon: Some("strata-kit-exclamation".to_owned()),
                label: Some("Conflict".to_owned()),
            }),
            dimmed: false,
            name_tone: Some(AnnotationTone::Danger),
            name_color: Some("#ff5555".to_owned()),
            cells: BTreeMap::from([(
                "c1".to_owned(),
                ColumnCell {
                    text: "Conflict".to_owned(),
                    tone: Some(AnnotationTone::Danger),
                    color: Some("#ff5555".to_owned()),
                    muted: false,
                    mono: false,
                    sort_rank: Some(70.0),
                    sort_text: None,
                },
            )]),
            a11y_label: Some("Conflict".to_owned()),
        },
    );

    let mut mid_items = BTreeMap::new();
    mid_items.insert(
        "a.rs".to_owned(),
        ItemAnnotation {
            badge: Some(ItemBadge {
                tone: AnnotationTone::Info,
                color: None,
                style: ItemBadgeStyle::Dot,
                icon: None,
                label: None,
            }),
            dimmed: true,
            name_tone: Some(AnnotationTone::Info),
            name_color: None,
            cells: BTreeMap::from([(
                "m1".to_owned(),
                ColumnCell {
                    text: "Synced".to_owned(),
                    tone: None,
                    color: None,
                    muted: false,
                    mono: false,
                    sort_rank: None,
                    sort_text: None,
                },
            )]),
            a11y_label: Some("Conflict".to_owned()), // duplicate of high
        },
    );

    let mut neg_items = BTreeMap::new();
    neg_items.insert(
        "only_neg.txt".to_owned(),
        ItemAnnotation {
            badge: Some(ItemBadge {
                tone: AnnotationTone::Neutral,
                color: None,
                style: ItemBadgeStyle::Dot,
                icon: None,
                label: None,
            }),
            dimmed: false,
            name_tone: None,
            name_color: None,
            cells: BTreeMap::new(),
            a11y_label: Some("é".repeat(200)), // 400 bytes -> capped safely at <= 256 bytes
        },
    );
    neg_items.insert(
        "a.rs".to_owned(),
        ItemAnnotation {
            badge: None,
            dimmed: false,
            name_tone: None,
            name_color: None,
            cells: BTreeMap::new(),
            a11y_label: Some("Extra label".to_owned()),
        },
    );

    let mut inactive_items = BTreeMap::new();
    inactive_items.insert(
        "clean_repo".to_owned(),
        ItemAnnotation {
            badge: Some(ItemBadge {
                tone: AnnotationTone::Neutral,
                color: None,
                style: ItemBadgeStyle::Icon,
                icon: Some("strata-git-branch".to_owned()),
                label: None,
            }),
            ..ItemAnnotation::default()
        },
    );

    let high_ann = DirectoryAnnotation {
        active: true,
        header_badges: vec![
            HeaderBadge {
                id: None,
                text: "h1".to_owned(),
                icon: None,
                tone: AnnotationTone::Neutral,
                color: None,
                copy_text: None,
            },
            HeaderBadge {
                id: None,
                text: "h2".to_owned(),
                icon: None,
                tone: AnnotationTone::Neutral,
                color: None,
                copy_text: None,
            },
            HeaderBadge {
                id: None,
                text: "h3-dropped".to_owned(),
                icon: None,
                tone: AnnotationTone::Neutral,
                color: None,
                copy_text: None,
            },
        ],
        items: high_items,
        ttl_ms: None,
    };
    let mid_ann = DirectoryAnnotation {
        active: true,
        header_badges: vec![
            HeaderBadge {
                id: None,
                text: "m1".to_owned(),
                icon: None,
                tone: AnnotationTone::Info,
                color: None,
                copy_text: None,
            },
            HeaderBadge {
                id: None,
                text: "m2-dropped-global".to_owned(),
                icon: None,
                tone: AnnotationTone::Info,
                color: None,
                copy_text: None,
            },
        ],
        items: mid_items,
        ttl_ms: None,
    };
    let neg_ann = DirectoryAnnotation {
        active: true,
        header_badges: Vec::new(),
        items: neg_items,
        ttl_ms: None,
    };
    let inactive_ann = DirectoryAnnotation {
        active: false,
        header_badges: vec![HeaderBadge {
            id: None,
            text: "suppressed".to_owned(),
            icon: None,
            tone: AnnotationTone::Warning,
            color: None,
            copy_text: None,
        }],
        items: inactive_items,
        ttl_ms: None,
    };

    // Pass inputs intentionally out of order to verify deterministic priority sorting.
    let composed = compose_directory_annotations(&[
        PluginAnnotationInput {
            manifest: &neg,
            source: PluginSource::User,
            annotation: &neg_ann,
        },
        PluginAnnotationInput {
            manifest: &mid,
            source: PluginSource::User,
            annotation: &mid_ann,
        },
        PluginAnnotationInput {
            manifest: &inactive,
            source: PluginSource::User,
            annotation: &inactive_ann,
        },
        PluginAnnotationInput {
            manifest: &high,
            source: PluginSource::User,
            annotation: &high_ann,
        },
    ]);

    // Columns: 4 from high + 4 from mid = 8 global cap (neg and inactive excluded).
    assert_eq!(composed.columns.len(), 8);
    assert_eq!(
        composed.columns[0].column_id,
        plugin_column_id("acme.high", "c1")
    );
    assert_eq!(
        composed.columns[3].column_id,
        plugin_column_id("acme.high", "c4")
    );
    assert_eq!(
        composed.columns[4].column_id,
        plugin_column_id("acme.mid", "m1")
    );
    assert!(!composed.columns.iter().any(|c| c.plugin_id == "acme.neg"));
    assert!(
        !composed
            .columns
            .iter()
            .any(|c| c.plugin_id == "acme.inactive")
    );

    // Header badges: 2 from high + 1 from mid = 3 global cap (inactive suppressed).
    let header_texts: Vec<&str> = composed
        .header_badges
        .iter()
        .map(|b| b.badge.text.as_str())
        .collect();
    assert_eq!(header_texts, vec!["h1", "h2", "m1"]);

    // Item "a.rs": high wins badge & name_tone; dimming is logical OR; cells merge; a11y dedups.
    let a = composed.items.get("a.rs").expect("a.rs present");
    assert_eq!(a.badge.as_ref().unwrap().tone, AnnotationTone::Danger);
    assert_eq!(a.badge_priority, 100);
    assert!(a.badge_beats_file_providers());
    assert!(a.dimmed);
    assert_eq!(a.name_tone, Some(AnnotationTone::Danger));
    assert_eq!(a.name_color.as_deref(), Some("#ff5555"));
    assert!(a.cells.contains_key(&plugin_column_id("acme.high", "c1")));
    assert!(a.cells.contains_key(&plugin_column_id("acme.mid", "m1")));
    assert_eq!(a.a11y_label.as_deref(), Some("Conflict, Extra label"));

    // Negative priority badge yields to file_providers; long UTF-8 a11y caps safely at <= 256 bytes.
    let neg_item = composed
        .items
        .get("only_neg.txt")
        .expect("only_neg present");
    assert_eq!(neg_item.badge_priority, -10);
    assert!(!neg_item.badge_beats_file_providers());
    let capped = neg_item.a11y_label.as_deref().unwrap();
    assert!(capped.len() <= MAX_COMPOSED_A11Y_BYTES);
    assert!(capped.is_char_boundary(capped.len()));

    // Inactive plugin still contributes item annotations (e.g. parent-dir clean repo chips).
    assert!(!composed.is_empty());
    assert!(composed.items.contains_key("clean_repo"));
    assert!(compose_directory_annotations(&[]).is_empty());
}

#[test]
fn cache_and_ui_store_respect_lru_epochs_ttl_and_scope_hint() {
    let mut cache = AnnotationCache::new(2);
    let now = Instant::now();
    let root = PathBuf::from("/repo");
    let dir_a = PathBuf::from("/repo/a");
    let dir_b = PathBuf::from("/repo/b");
    let dir_c = PathBuf::from("/repo/c");

    let ann_with_ttl = DirectoryAnnotation {
        active: true,
        header_badges: Vec::new(),
        items: BTreeMap::new(),
        ttl_ms: Some(500),
    };
    cache.insert(
        "p1".to_owned(),
        dir_a.clone(),
        CachedAnnotation {
            scope_root: Some(root.clone()),
            scope_epoch: 1,
            config_rev: 1,
            result: Some(ann_with_ttl.clone()),
            computed_at: now,
        },
    );
    cache.insert(
        "p1".to_owned(),
        dir_b.clone(),
        CachedAnnotation {
            scope_root: Some(root.clone()),
            scope_epoch: 1,
            config_rev: 1,
            result: Some(DirectoryAnnotation::default()),
            computed_at: now,
        },
    );

    // Hit on dir_a refreshes its LRU position; inserting dir_c evicts dir_b.
    assert!(
        cache
            .get(&CacheLookup {
                plugin_id: "p1",
                canonical_dir: &dir_a,
                scope_root: Some(&root),
                scope_epoch: 1,
                config_rev: 1,
                now: now + Duration::from_millis(100),
            })
            .is_some()
    );
    cache.insert(
        "p1".to_owned(),
        dir_c.clone(),
        CachedAnnotation {
            scope_root: Some(root.clone()),
            scope_epoch: 1,
            config_rev: 1,
            result: None,
            computed_at: now,
        },
    );
    assert_eq!(cache.len(), 2);
    assert!(
        cache
            .get(&CacheLookup {
                plugin_id: "p1",
                canonical_dir: &dir_b,
                scope_root: Some(&root),
                scope_epoch: 1,
                config_rev: 1,
                now,
            })
            .is_none()
    );

    // TTL expiration & epoch mismatch invalidate dir_a.
    assert!(
        cache
            .get(&CacheLookup {
                plugin_id: "p1",
                canonical_dir: &dir_a,
                scope_root: Some(&root),
                scope_epoch: 2,
                config_rev: 1,
                now,
            })
            .is_none()
    );
    cache.insert(
        "p1".to_owned(),
        dir_a.clone(),
        CachedAnnotation {
            scope_root: Some(root.clone()),
            scope_epoch: 2,
            config_rev: 1,
            result: Some(ann_with_ttl),
            computed_at: now,
        },
    );
    assert!(
        cache
            .get(&CacheLookup {
                plugin_id: "p1",
                canonical_dir: &dir_a,
                scope_root: Some(&root),
                scope_epoch: 2,
                config_rev: 1,
                now: now + Duration::from_millis(600),
            })
            .is_none(),
        "expired ttl_ms must miss"
    );
    cache.invalidate_scope_root(&root);
    assert_eq!(cache.len(), 0);

    // UI AnnotationStore tracks monotonic revs and last-active scope hint without FS I/O.
    let mut store = AnnotationStore::default();
    let loc = Location::local(PathBuf::from("/nonexistent/raw/location"));
    let composed = Arc::new(compose_directory_annotations(&[PluginAnnotationInput {
        manifest: &manifest_with_annotations("p1", "P1", 10, vec![col_decl("s", "Status")]),
        source: PluginSource::User,
        annotation: &DirectoryAnnotation {
            active: true,
            ..DirectoryAnnotation::default()
        },
    }]));

    assert!(store.upsert(loc.clone(), Some(root.clone()), Arc::clone(&composed)));
    assert_eq!(store.rev_for(&loc), 1);
    assert_eq!(store.global_rev(), 1);
    assert_eq!(store.scope_root_for(&loc), Some(root.as_path()));
    assert_eq!(store.last_active_scope_root(), Some(root.as_path()));
    assert_eq!(
        store.last_active_columns_for_scope(&root).map(<[_]>::len),
        Some(1)
    );
    // Identical re-upsert is a no-op.
    assert!(!store.upsert(loc.clone(), Some(root.clone()), composed));
    assert_eq!(store.rev_for(&loc), 1);

    assert!(store.clear());
    assert!(store.get(&loc).is_none());
    assert!(store.last_active_scope_root().is_none());
    assert_eq!(store.global_rev(), 2);
}

#[test]
fn exclude_paths_expands_tilde_and_ancestor_probe_computes_rel_dir() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let home = tmp.path().join("home");
    let excluded_repo = home.join("huge/monorepo");
    let nested = excluded_repo.join("crates/app");
    fs::create_dir_all(&nested).expect("mkdir nested");
    create_full_git_dir(&excluded_repo.join(".git"));

    let canon_nested = fs::canonicalize(&nested).expect("canon nested");
    let canon_repo = fs::canonicalize(&excluded_repo).expect("canon repo");

    let (found_root, rel_dir) = find_ancestor_scope_root(&canon_nested, &[".git".to_owned()]);
    assert_eq!(found_root.as_deref(), Some(canon_repo.as_path()));
    assert_eq!(rel_dir.as_deref(), Some("crates/app"));

    let (root_self, rel_self) = find_ancestor_scope_root(&canon_repo, &[".git".to_owned()]);
    assert_eq!(root_self.as_deref(), Some(canon_repo.as_path()));
    assert_eq!(rel_self.as_deref(), Some(""));

    assert!(matches_excluded_prefix(
        "~/huge/monorepo",
        Some(&home),
        &canon_nested,
        Some(&canon_repo)
    ));
    assert!(!matches_excluded_prefix(
        "~/other",
        Some(&home),
        &canon_nested,
        Some(&canon_repo)
    ));
    // Relative exclude_paths entries must be rejected (never resolved against process CWD).
    for rel in [".", "crates", "crates/app", "../huge/monorepo"] {
        assert!(
            !matches_excluded_prefix(rel, Some(&home), &canon_nested, Some(&canon_repo)),
            "relative exclude path '{rel}' must be ignored"
        );
    }
}

#[test]
fn ui_tone_resolution_icon_fallbacks_and_badge_precedence() {
    use super::compose::ComposedItemAnnotation;
    use super::ui;
    use strata_components::thumbnails::CornerBadge;
    use strata_kit::look::Look;

    let look = Look::default();
    let c = &look.kit.c;

    // 1. Tone foreground, chip fill, and header pill tokens match Look semantic palette.
    assert_eq!(ui::tone_fg(&look, AnnotationTone::Danger), c.danger.fg);
    assert_eq!(ui::tone_fg(&look, AnnotationTone::Warning), c.warning.fg);
    assert_eq!(ui::tone_fg(&look, AnnotationTone::Info), c.info.fg);
    assert_eq!(ui::tone_fg(&look, AnnotationTone::Success), c.success.fg);
    assert_eq!(ui::tone_fg(&look, AnnotationTone::Accent), c.text_accent);
    assert_eq!(ui::tone_fg(&look, AnnotationTone::Neutral), c.text_muted);
    assert_eq!(ui::tone_fg(&look, AnnotationTone::Muted), c.text_faint);

    assert_eq!(ui::chip_fill(&look, AnnotationTone::Accent), c.bg_accent);
    assert_eq!(ui::chip_fill(&look, AnnotationTone::Neutral), c.icon_muted);
    assert_eq!(ui::chip_fill(&look, AnnotationTone::Muted), c.icon_faint);

    let warn_pill = ui::header_pill_style(&look, AnnotationTone::Warning);
    assert_eq!(warn_pill.fill, c.warning.bg);
    assert_eq!(warn_pill.border, c.warning.border);
    assert_eq!(warn_pill.fg, c.warning.fg);
    let accent_pill = ui::header_pill_style(&look, AnnotationTone::Accent);
    assert_eq!(accent_pill.fg, c.text_accent);
    assert_eq!(accent_pill.fill, look.kit.alpha(c.bg_accent, 0.16));
    assert_eq!(accent_pill.border, look.kit.alpha(c.bg_accent, 0.42));

    // 2. Unknown badge icon degrades gracefully to dot; unknown header icon omits icon;
    // explicit hex colour overrides semantic tone.
    let known = ui::resolve_chip(
        &look,
        &ItemBadge {
            tone: AnnotationTone::Warning,
            color: None,
            style: ItemBadgeStyle::Icon,
            icon: Some("strata-pencil".into()),
            label: None,
        },
    );
    assert!(!known.dot && known.icon.is_some());
    assert_eq!(known.ink, look.ink_on(known.fill));

    let custom_hex = ui::parse_hex_color("#ff6600").expect("valid hex");
    let custom_chip = ui::resolve_chip(
        &look,
        &ItemBadge {
            tone: AnnotationTone::Warning,
            color: Some("#ff6600".into()),
            style: ItemBadgeStyle::Icon,
            icon: Some("strata-pencil".into()),
            label: None,
        },
    );
    assert_eq!(custom_chip.fill, custom_hex);
    assert_eq!(custom_chip.ink, look.ink_on(custom_hex));
    assert_eq!(
        ui::resolve_tone_or_color(&look, Some("#ff6600"), Some(AnnotationTone::Warning)),
        Some(custom_hex)
    );
    assert_eq!(
        ui::resolve_tone_or_color(&look, Some("invalid"), Some(AnnotationTone::Warning)),
        Some(c.warning.fg)
    );

    let unknown = ui::resolve_chip(
        &look,
        &ItemBadge {
            tone: AnnotationTone::Warning,
            color: None,
            style: ItemBadgeStyle::Icon,
            icon: Some("strata-nonexistent-icon".into()),
            label: None,
        },
    );
    assert!(unknown.dot && unknown.icon.is_none());

    let hb_unknown = HeaderBadge {
        id: None,
        text: "branch".into(),
        icon: Some("strata-nonexistent-icon".into()),
        tone: AnnotationTone::Neutral,
        color: Some("#ff6600".into()),
        copy_text: None,
    };
    assert!(ui::resolve_header_icon(&look, &hb_unknown).is_none());
    let custom_pill = ui::header_pill_style_for(&look, &hb_unknown);
    assert_eq!(custom_pill.fg, custom_hex);
    assert_eq!(custom_pill.fill, look.kit.alpha(custom_hex, 0.16));

    // 3. Subtle badge shows only when badge is present and name_tone/name_color are None.
    let clean_repo = ComposedItemAnnotation {
        badge: Some(ItemBadge {
            tone: AnnotationTone::Neutral,
            color: Some("#ff6600".into()),
            style: ItemBadgeStyle::Icon,
            icon: Some("strata-git-branch".into()),
            label: None,
        }),
        badge_priority: 100,
        name_tone: None,
        ..ComposedItemAnnotation::default()
    };
    let subtle = ui::resolve_subtle_badge(&look, &clean_repo).expect("subtle badge");
    assert!(!subtle.dot && subtle.icon.is_some());
    assert_eq!(subtle.color, Some(custom_hex));

    let dirty_item = ComposedItemAnnotation {
        name_tone: Some(AnnotationTone::Warning),
        ..clean_repo.clone()
    };
    assert!(ui::resolve_subtle_badge(&look, &dirty_item).is_none());

    // 4. Corner badge precedence against file_providers raster pixels.
    let provider_px = rune::Pixels::new();
    let high_prio = ui::resolve_corner_badge(&look, Some(&clean_repo), Some(provider_px.clone()));
    assert!(matches!(high_prio, Some(CornerBadge::Chip(_))));

    let low_prio_item = ComposedItemAnnotation {
        badge_priority: -10,
        ..clean_repo
    };
    let yielded = ui::resolve_corner_badge(&look, Some(&low_prio_item), Some(provider_px));
    assert!(matches!(yielded, Some(CornerBadge::Pixels(_))));
    let fallback = ui::resolve_corner_badge(&look, Some(&low_prio_item), None);
    assert!(matches!(fallback, Some(CornerBadge::Chip(_))));
}
