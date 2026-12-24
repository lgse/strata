// SPDX-License-Identifier: MIT

use std::{
    fs,
    os::unix::fs::symlink,
    path::Path,
    time::{Duration, Instant},
};

use super::*;

fn labels(templates: &[Template]) -> Vec<&str> {
    templates.iter().map(|t| t.label.as_str()).collect()
}

fn names(dir: &Path) -> Vec<String> {
    let mut names: Vec<_> = fs::read_dir(dir)
        .expect("the store exists")
        .map(|entry| {
            entry
                .expect("entry")
                .file_name()
                .to_string_lossy()
                .into_owned()
        })
        .collect();
    names.sort();
    names
}

#[test]
fn discovery_labels_sorts_and_skips_what_is_not_a_template() {
    let store = tempfile::tempdir().expect("temporary folder");
    let dir = store.path();
    for name in [
        "report (1).docx",
        "report.docx",
        "Invoice.xlsx",
        "notes",
        "archive.tar.gz",
        ".gitignore",
        ".adding-1-0",
    ] {
        fs::write(dir.join(name), b"template").expect("test fixture");
    }
    fs::create_dir(dir.join("folder")).expect("test fixture");
    symlink(dir.join("missing"), dir.join("broken.txt")).expect("test fixture");
    symlink(dir.join("notes"), dir.join("linked.md")).expect("test fixture");

    let found = discover(dir);
    assert_eq!(
        labels(&found),
        [
            ".gitignore",
            "archive.tar.gz",
            "Invoice.xlsx",
            "linked.md",
            "notes",
            "report.docx",
            "report (1).docx"
        ]
    );
    assert!(found.iter().all(|t| t.path.parent() == Some(dir)));
    assert!(discover(&dir.join("absent")).is_empty());
}

#[test]
fn adding_copies_the_file_and_numbers_taken_names() {
    let (store, sources) = (
        tempfile::tempdir().expect("temporary folder"),
        tempfile::tempdir().expect("temporary folder"),
    );
    let dir = store.path().join("templates");
    let report = sources.path().join("Report.docx");
    let plain = sources.path().join("README");
    let hidden = sources.path().join(".gitignore");
    fs::write(&report, b"styled report").expect("test fixture");
    fs::write(&plain, b"readme").expect("test fixture");
    fs::write(&hidden, b"target").expect("test fixture");

    for (source, expected) in [
        (&report, "Report.docx"),
        (&report, "Report (1).docx"),
        (&report, "Report (2).docx"),
        (&plain, "README"),
        (&plain, "README (1)"),
        (&hidden, ".gitignore"),
        (&hidden, ".gitignore (1)"),
    ] {
        let added = add_template(&dir, source).expect("the file is added");
        assert_eq!(added, dir.join(expected));
        assert_eq!(
            fs::read(&added).expect("test fixture"),
            fs::read(source).expect("test fixture")
        );
    }
    // The source stays put, and no staged copy is left behind.
    assert!(report.is_file());
    assert_eq!(
        names(&dir),
        [
            ".gitignore",
            ".gitignore (1)",
            "README",
            "README (1)",
            "Report (1).docx",
            "Report (2).docx",
            "Report.docx"
        ]
    );
}

#[test]
fn adding_refuses_folders_and_missing_files() {
    let (store, sources) = (
        tempfile::tempdir().expect("temporary folder"),
        tempfile::tempdir().expect("temporary folder"),
    );
    let dir = store.path().join("templates");
    for source in [
        sources.path().to_path_buf(),
        sources.path().join("absent.txt"),
    ] {
        assert!(matches!(
            add_template(&dir, &source),
            Err(AddError::NotAFile)
        ));
    }
    assert!(!dir.exists() || names(&dir).is_empty());
}

#[test]
fn removing_deletes_only_stored_templates() {
    let (store, other) = (
        tempfile::tempdir().expect("temporary folder"),
        tempfile::tempdir().expect("temporary folder"),
    );
    let dir = store.path();
    let stored = dir.join("Report.docx");
    let outside = other.path().join("Keep.txt");
    fs::write(&stored, b"x").expect("test fixture");
    fs::write(&outside, b"x").expect("test fixture");

    assert!(remove_template(dir, &outside).is_err());
    assert!(outside.is_file());
    remove_template(dir, &stored).expect("a stored template is removed");
    assert!(!stored.exists());
}

fn wait_for(catalog: &TemplateCatalog, done: impl Fn(&[Template]) -> bool) -> bool {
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
fn catalog_follows_adds_and_removals_in_a_store_created_later_and_tells_listeners() {
    let context = glib::MainContext::default();
    let _owner = context.acquire().expect("the default main context is free");
    let (home, sources) = (
        tempfile::tempdir().expect("temporary folder"),
        tempfile::tempdir().expect("temporary folder"),
    );
    let dir = home.path().join("templates");
    let source = sources.path().join("Report.docx");
    fs::write(&source, b"styled report").expect("test fixture");
    let catalog = TemplateCatalog::new(Some(dir.clone()));
    assert!(catalog.templates().is_empty());
    let (heard, stopping) = (Rc::new(Cell::new(0)), Rc::new(Cell::new(0)));
    let counter = heard.clone();
    catalog.connect_changed(move || {
        counter.set(counter.get() + 1);
        glib::ControlFlow::Continue
    });
    let once = stopping.clone();
    catalog.connect_changed(move || {
        once.set(once.get() + 1);
        glib::ControlFlow::Break
    });

    // A rescan that finds the same list tells no one.
    catalog.refresh();
    let settle = Instant::now() + Duration::from_millis(300);
    while Instant::now() < settle {
        context.iteration(false);
    }
    assert_eq!(heard.get(), 0);

    let added = add_template(&dir, &source).expect("test fixture");
    assert!(
        wait_for(&catalog, |t| labels(t) == ["Report.docx"]),
        "a template added to a store created later was not picked up"
    );
    assert_eq!((heard.get(), stopping.get()), (1, 1));
    remove_template(&dir, &added).expect("test fixture");
    assert!(
        wait_for(&catalog, <[Template]>::is_empty),
        "a removed template was still listed"
    );
    assert_eq!(
        (heard.get(), stopping.get()),
        (2, 1),
        "a listener that stopped was called again"
    );
}
