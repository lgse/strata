// SPDX-License-Identifier: MIT

use std::{
    fs,
    os::unix::fs::symlink,
    path::Path,
    sync::{Arc, Mutex},
};

use strata_plugin_ir::PreviewFileInfo;

use super::FsScope;
use crate::error::HostError;

struct Fixture {
    _tmp: tempfile::TempDir,
    scope: FsScope,
    active: Arc<Mutex<Option<PreviewFileInfo>>>,
    root: std::path::PathBuf,
}

fn file_info(path: &Path) -> PreviewFileInfo {
    PreviewFileInfo {
        path: path.to_string_lossy().into_owned(),
        name: "photo.raw".to_owned(),
        stem: "photo".to_owned(),
        extension: Some("raw".to_owned()),
        mime: "application/octet-stream".to_owned(),
        size: 0,
        modified_unix: None,
        is_symlink: false,
    }
}

/// `plugin/`, `shots/photo.raw` + `shots/photo.xmp`, `repo/notes.txt`, `private/secret.txt`, and
/// `shots/escape -> private`.
fn fixture() -> Fixture {
    let tmp = tempfile::tempdir().expect("tempdir");
    let root = fs::canonicalize(tmp.path()).expect("canonical tempdir");
    for dir in ["plugin", "shots", "repo", "private"] {
        fs::create_dir(root.join(dir)).expect("create dir");
    }
    for file in [
        "plugin/data.json",
        "shots/photo.raw",
        "shots/photo.xmp",
        "repo/notes.txt",
        "private/secret.txt",
    ] {
        fs::write(root.join(file), b"x").expect("write file");
    }
    symlink(root.join("private"), root.join("shots/escape")).expect("symlink");
    let active = Arc::new(Mutex::new(None));
    let scope = FsScope::new(&root.join("plugin"), Arc::clone(&active));
    Fixture {
        _tmp: tmp,
        scope,
        active,
        root,
    }
}

fn path_in(fixture: &Fixture, rel: &str) -> String {
    fixture.root.join(rel).to_string_lossy().into_owned()
}

#[test]
fn a_plugin_reads_its_own_folder_and_the_previewed_files_folder_only() {
    let fixture = fixture();
    assert!(
        fixture
            .scope
            .resolve(&path_in(&fixture, "plugin/data.json"))
            .is_ok()
    );
    assert!(matches!(
        fixture.scope.resolve(&path_in(&fixture, "shots/photo.xmp")),
        Err(HostError::Denied(_))
    ));

    *fixture.active.lock().expect("lock") = Some(file_info(&fixture.root.join("shots/photo.raw")));
    assert_eq!(
        fixture
            .scope
            .resolve(&path_in(&fixture, "shots/photo.xmp"))
            .expect("sidecar"),
        Some(path_in(&fixture, "shots/photo.xmp"))
    );
    assert!(matches!(
        fixture
            .scope
            .resolve(&path_in(&fixture, "private/secret.txt")),
        Err(HostError::Denied(_))
    ));

    *fixture.active.lock().expect("lock") = None;
    assert!(matches!(
        fixture.scope.resolve(&path_in(&fixture, "shots/photo.xmp")),
        Err(HostError::Denied(_))
    ));
}

#[test]
fn links_parent_components_and_relative_paths_do_not_lead_out() {
    let fixture = fixture();
    *fixture.active.lock().expect("lock") = Some(file_info(&fixture.root.join("shots/photo.raw")));

    for escaping in [
        path_in(&fixture, "shots/escape/secret.txt"),
        path_in(&fixture, "shots/../private/secret.txt"),
        "shots/photo.xmp".to_owned(),
        String::new(),
    ] {
        assert!(
            matches!(
                fixture.scope.resolve(&escaping),
                Err(HostError::Denied(_) | HostError::InvalidArgument(_))
            ),
            "'{escaping}' must be refused"
        );
    }
}

#[test]
fn a_missing_path_is_reported_inside_and_denied_outside() {
    let fixture = fixture();
    *fixture.active.lock().expect("lock") = Some(file_info(&fixture.root.join("shots/photo.raw")));
    let absent = path_in(&fixture, "shots/absent.xmp");

    assert_eq!(fixture.scope.resolve(&absent).expect("inside"), None);
    assert!(matches!(
        fixture.scope.existing(&absent),
        Err(HostError::NotFound(_))
    ));
    assert!(matches!(
        fixture
            .scope
            .resolve(&path_in(&fixture, "private/absent.txt")),
        Err(HostError::Denied(_))
    ));
}

#[test]
fn an_annotation_hook_reads_its_directory_until_it_returns() {
    let fixture = fixture();
    let notes = path_in(&fixture, "repo/notes.txt");
    {
        let _annotating = fixture.scope.annotating(&fixture.root.join("repo"));
        assert!(fixture.scope.resolve(&notes).is_ok());
    }
    assert!(matches!(
        fixture.scope.resolve(&notes),
        Err(HostError::Denied(_))
    ));
}
