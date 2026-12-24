// SPDX-License-Identifier: MIT

use std::{
    fs,
    os::unix::fs::symlink,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

use super::*;

fn touch(root: &Path, relative: &str) -> PathBuf {
    let path = root.join(relative);
    fs::create_dir_all(path.parent().expect("a template path has a parent")).expect("test fixture");
    fs::write(&path, b"template").expect("test fixture");
    path
}

/// The tree as `label` / `label/` strings, depth first, for compact assertions.
fn outline(nodes: &[TemplateNode]) -> Vec<String> {
    let mut lines = Vec::new();
    collect_outline(nodes, "", &mut lines);
    lines
}

fn collect_outline(nodes: &[TemplateNode], prefix: &str, lines: &mut Vec<String>) {
    for node in nodes {
        match node {
            TemplateNode::File { label, .. } => lines.push(format!("{prefix}{label}")),
            TemplateNode::Folder { label, children } => {
                let nested = format!("{prefix}{label}/");
                lines.push(nested.clone());
                collect_outline(children, &nested, lines);
            }
        }
    }
}

fn file_count(nodes: &[TemplateNode]) -> usize {
    nodes
        .iter()
        .map(|node| match node {
            TemplateNode::File { .. } => 1,
            TemplateNode::Folder { children, .. } => file_count(children),
        })
        .sum()
}

#[test]
fn discovery_filters_labels_nests_and_sorts() {
    let cases: &[(&str, &[&str], &[&str])] = &[
        (
            "hidden and backup files are skipped",
            &[".hidden.txt", "notes.txt~", "Kept.txt"],
            &["Kept"],
        ),
        (
            "only the last extension is stripped",
            &["Report.docx", "notes", "archive.tar.gz"],
            &["archive.tar", "notes", "Report"],
        ),
        (
            "folders with templates nest and empty or hidden folders are dropped",
            &["Office/Letter.odt", "Office/Deep/Memo.md", ".cache/a.txt"],
            &[
                "Office/",
                "Office/Deep/",
                "Office/Deep/Memo",
                "Office/Letter",
            ],
        ),
        (
            "labels sort case-insensitively in natural order",
            &["file10.txt", "File2.txt", "apple.txt", "Banana.txt"],
            &["apple", "Banana", "File2", "file10"],
        ),
    ];
    for (name, files, expected) in cases {
        let root = tempfile::tempdir().expect("temporary folder");
        for file in *files {
            touch(root.path(), file);
        }
        fs::create_dir(root.path().join("Empty")).expect("test fixture");
        assert_eq!(outline(&discover(root.path())), *expected, "{name}");
    }
}

#[test]
fn discovery_returns_file_paths() {
    let root = tempfile::tempdir().expect("temporary folder");
    let path = touch(root.path(), "Sheets/Budget.ods");
    let expected = vec![TemplateNode::Folder {
        label: "Sheets".into(),
        children: vec![TemplateNode::File {
            path,
            label: "Budget".into(),
        }],
    }];
    assert_eq!(discover(root.path()), expected);
}

#[test]
fn discovery_follows_symlinks_and_skips_broken_ones() {
    let root = tempfile::tempdir().expect("temporary folder");
    let elsewhere = tempfile::tempdir().expect("temporary folder");
    let target = touch(elsewhere.path(), "Shared.md");
    touch(elsewhere.path(), "Linked/Inner.txt");
    symlink(&target, root.path().join("Shared.md")).expect("test fixture");
    symlink(elsewhere.path().join("Linked"), root.path().join("Linked")).expect("test fixture");
    symlink(root.path().join("missing"), root.path().join("Broken.txt")).expect("test fixture");

    assert_eq!(
        outline(&discover(root.path())),
        ["Linked/", "Linked/Inner", "Shared"]
    );
}

#[test]
fn discovery_stops_at_the_depth_limit() {
    let root = tempfile::tempdir().expect("temporary folder");
    let folders = |count: usize| "d/".repeat(count);
    touch(root.path(), &format!("{}deepest.txt", folders(MAX_DEPTH)));
    touch(
        root.path(),
        &format!("{}too-deep.txt", folders(MAX_DEPTH + 1)),
    );

    let lines = outline(&discover(root.path()));
    assert!(
        lines.iter().any(|line| line.ends_with("/deepest")),
        "{lines:?}"
    );
    assert!(
        !lines.iter().any(|line| line.ends_with("too-deep")),
        "{lines:?}"
    );
}

#[test]
fn discovery_stops_at_the_total_limit() {
    let root = tempfile::tempdir().expect("temporary folder");
    for index in 0..MAX_TEMPLATES {
        touch(root.path(), &format!("a/{index}.txt"));
    }
    touch(root.path(), "b/over-limit.txt");

    let nodes = discover(root.path());
    assert_eq!(file_count(&nodes), MAX_TEMPLATES);
    assert!(!outline(&nodes).iter().any(|line| line.starts_with("b/")));
}

#[test]
fn discovery_of_a_missing_folder_is_empty() {
    let root = tempfile::tempdir().expect("temporary folder");
    assert!(discover(&root.path().join("missing")).is_empty());
}

#[test]
fn templates_dir_rejects_unset_missing_files_and_home() {
    let home = tempfile::tempdir().expect("temporary folder");
    let templates = home.path().join("Templates");
    fs::create_dir(&templates).expect("test fixture");
    let file = touch(home.path(), "not-a-folder");
    let home_alias = home.path().join("home-link");
    symlink(home.path(), &home_alias).expect("test fixture");

    let cases: &[(&str, Option<PathBuf>, Option<PathBuf>)] = &[
        ("unset", None, None),
        ("a real folder", Some(templates.clone()), Some(templates)),
        ("missing", Some(home.path().join("missing")), None),
        ("a file", Some(file), None),
        ("home itself", Some(home.path().to_path_buf()), None),
        ("home through a symlink", Some(home_alias), None),
    ];
    for (name, special, expected) in cases {
        assert_eq!(
            templates_dir_in(special.clone(), home.path()),
            *expected,
            "{name}"
        );
    }
}

fn wait_for(catalog: &TemplateCatalog, done: impl Fn(&[TemplateNode]) -> bool) -> bool {
    let context = glib::MainContext::default();
    let deadline = Instant::now() + Duration::from_secs(10);
    while Instant::now() < deadline {
        if done(&catalog.templates()) {
            return true;
        }
        context.iteration(false);
        std::thread::sleep(Duration::from_millis(10));
    }
    false
}

#[test]
fn catalog_picks_up_new_templates_and_a_folder_created_later() {
    let context = glib::MainContext::default();
    let _owner = context.acquire().expect("the default main context is free");
    let home = tempfile::tempdir().expect("temporary folder");
    let dir = home.path().join("Templates");
    let catalog = TemplateCatalog::new(Some(dir.clone()));
    assert!(catalog.templates().is_empty());

    fs::create_dir(&dir).expect("test fixture");
    touch(&dir, "First.txt");
    assert!(
        wait_for(&catalog, |nodes| outline(nodes) == ["First"]),
        "creating the templates folder was not picked up"
    );

    touch(&dir, "Office/Second.odt");
    assert!(
        wait_for(&catalog, |nodes| outline(nodes)
            == ["First", "Office/", "Office/Second"]),
        "a template in a new subfolder was not picked up"
    );

    touch(&dir, "Office/Third.odt");
    assert!(
        wait_for(&catalog, |nodes| file_count(nodes) == 3),
        "a template added to a watched subfolder was not picked up"
    );
}
