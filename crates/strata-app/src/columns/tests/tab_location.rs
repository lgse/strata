// SPDX-License-Identifier: MIT

use std::{cell::RefCell, rc::Rc};

use rune::{Key, KeyEvent, Mods};
use strata_core::model::{EntryKind, FileEntry, Location, MetadataValue};
use strata_fs::services::{
    DirectoryEvent, DirectoryRequest, FileSource, LoadHandle, LocationValidationError,
};

use super::{MODULE, find, folder_name, hosted, idle, open, text, wait};
use crate::{
    host::offscreen::Offscreen,
    shell::{
        self,
        tabs::{open as open_tab, show as show_tab, shown_tab},
    },
    test_support::{fixture, hosted_with_source, send_key},
};

fn row_pt(host: &mut Offscreen, depth: usize, name: &str, icon: bool) -> (f32, f32) {
    let seg = format!("/{}/", host.app().columns.column_key(depth).expect("col"));
    let [x, y, w, h] = host
        .runtime()
        .elements()
        .into_iter()
        .find(|el| {
            !el.exiting
                && el.text.as_deref() == Some(name)
                && el.path.contains(&seg)
                && el.path.contains("/viewport/rows/")
        })
        .expect("row")
        .visible;
    (
        if icon {
            (x - 10.0).max(1.0)
        } else {
            x + w.min(24.0) / 2.0
        },
        y + h / 2.0,
    )
}
fn tab_labels(host: &Offscreen) -> Vec<String> {
    find(&host.tree(), &|n| n["role"] == "tab")
        .into_iter()
        .map(|n| text(n, "name"))
        .collect()
}
fn ptr(host: &mut Offscreen, (x, y): (f32, f32), down: bool) {
    if down {
        host.runtime().pointer_move(x, y);
        host.turn();
        host.runtime().pointer_down(x, y);
    } else {
        host.runtime().pointer_up(x, y);
    }
    host.turn();
    idle(host);
}
fn click_pt(host: &mut Offscreen, pt: (f32, f32)) {
    ptr(host, pt, true);
    ptr(host, pt, false);
}
fn esc(host: &mut Offscreen) {
    send_key(
        host,
        KeyEvent {
            key: Key::Escape,
            mods: Mods::default(),
        },
    );
    host.turn();
    idle(host);
}

#[test]
fn parent_folder_press_holds_title_and_releases_on_drag_escape_view_or_release() {
    hosted(
        "tab_location::parent_folder_press_holds_title_and_releases_on_drag_escape_view_or_release",
        |mut host| {
            let root = fixture();
            let parent = folder_name(root.path());
            let parent_title = format!("{parent} — Strata");
            open(&mut host, root.path());

            let activate_docs = |h: &mut Offscreen| {
                let p0 = row_pt(h, 0, "documents", false);
                click_pt(h, p0);
                wait(h, "docs", |s| {
                    s.pane("documents")
                        .is_some_and(|p| p.names().contains(&"report.md"))
                });
                let p1 = row_pt(h, 1, "report.md", false);
                click_pt(h, p1);
                assert_eq!(h.app().title(), "documents — Strata");
            };
            activate_docs(&mut host);

            // Clicking open folder keeps title; sibling press holds until release.
            let doc_icon = row_pt(&mut host, 0, "documents", true);
            ptr(&mut host, doc_icon, true);
            assert_eq!(host.app().title(), "documents — Strata");
            ptr(&mut host, doc_icon, false);

            let arch = row_pt(&mut host, 0, "archive", false);
            ptr(&mut host, arch, true);
            assert_eq!(host.app().title(), "documents — Strata");
            ptr(&mut host, arch, false);
            wait(&mut host, "archive", |s| s.pane("archive").is_some());
            assert_eq!(host.app().title(), "archive — Strata");

            // Drag away, Escape, and view switch each release a pressed hold.
            for kind in ["drag", "esc", "view"] {
                activate_docs(&mut host);
                let pt = row_pt(&mut host, 0, "archive", false);
                ptr(&mut host, pt, true);
                match kind {
                    "drag" => {
                        for s in 1..=6 {
                            host.runtime()
                                .pointer_move(pt.0 + s as f32 * 8.0, pt.1 + s as f32 * 4.0);
                            host.turn();
                        }
                        idle(&mut host);
                        assert_eq!(host.app().title(), parent_title);
                        esc(&mut host);
                        ptr(&mut host, (pt.0 + 48.0, pt.1 + 24.0), false);
                    }
                    "esc" => {
                        esc(&mut host);
                        assert_eq!(host.app().title(), parent_title);
                        ptr(&mut host, pt, false);
                    }
                    _ => {
                        host.runtime()
                            .update(|a, tx| assert!(shell::show_view(a, "list", tx)));
                        idle(&mut host);
                        assert_eq!(host.app().title(), parent_title);
                        ptr(&mut host, pt, false);
                    }
                }
            }
        },
    );
}

type Validation = Rc<dyn Fn(Result<(), LocationValidationError>)>;

#[derive(Default)]
struct DeferredRemoteValidation(RefCell<Option<Validation>>);

fn remote_entry(uri: &str, kind: EntryKind) -> FileEntry {
    let loc = Location::uri(uri);
    let name = loc.display_name();
    FileEntry {
        location: loc,
        thumbnail_path: None,
        native_name: name.clone().into(),
        display_name: name,
        kind,
        size: MetadataValue::Unknown,
        modified_unix_seconds: MetadataValue::Unknown,
        created_unix_seconds: MetadataValue::Unknown,
        recent_unix_seconds: MetadataValue::Unknown,
        recent_uri: None,
        mode: MetadataValue::Unknown,
        image_dimensions: MetadataValue::Unknown,
        child_count: MetadataValue::Unknown,
        duration_seconds: MetadataValue::Unknown,
        listable: MetadataValue::Unknown,
        is_hidden: false,
    }
}

impl FileSource for DeferredRemoteValidation {
    fn validate_location(&self, _: &Location) -> Result<(), LocationValidationError> {
        Ok(())
    }
    fn validate_location_async(&self, _: Location, emit: Validation) -> LoadHandle {
        self.0.replace(Some(emit));
        LoadHandle::new(|| {})
    }
    fn enumerate(&self, req: DirectoryRequest, emit: Rc<dyn Fn(DirectoryEvent)>) -> LoadHandle {
        let entries = match req.location.uri_value() {
            Some("sftp://f/p") => vec![
                remote_entry("sftp://f/p/a", EntryKind::Directory),
                remote_entry("sftp://f/p/b", EntryKind::Directory),
            ],
            Some("sftp://f/p/a") => vec![remote_entry("sftp://f/p/a/n.txt", EntryKind::File)],
            _ => Vec::new(),
        };
        if !entries.is_empty() {
            emit(DirectoryEvent::Batch {
                request_id: req.id,
                entries,
            });
        }
        emit(DirectoryEvent::Finished {
            request_id: req.id,
            truncated: false,
            can_trash: None,
            can_delete: None,
        });
        LoadHandle::new(|| {})
    }
}

#[test]
fn remote_folder_click_holds_tab_and_window_title_until_validation_settles() {
    let source = Rc::new(DeferredRemoteValidation::default());
    let shared = source.clone();
    hosted_with_source(
        MODULE,
        "tab_location::remote_folder_click_holds_tab_and_window_title_until_validation_settles",
        move || shared.clone(),
        move |mut host| {
            let parent = Location::uri("sftp://f/p");
            host.app().open(parent.clone());
            if let Some(c) = source.0.take() {
                c(Ok(()));
            }
            wait(&mut host, "p", |s| {
                s.pane("p").is_some_and(|p| p.names().contains(&"a"))
            });
            idle(&mut host);

            let first = shown_tab(host.app());
            host.runtime().update(|a, tx| {
                open_tab(a, Some(Location::uri("sftp://f/other")), 1, tx);
            });
            if let Some(c) = source.0.take() {
                c(Ok(()));
            }
            idle(&mut host);
            host.runtime()
                .update(|a, tx| assert!(show_tab(a, first, tx)));
            idle(&mut host);

            let pa = row_pt(&mut host, 0, "a", false);
            click_pt(&mut host, pa);
            source.0.take().unwrap()(Ok(()));
            wait(&mut host, "a", |s| {
                s.pane("a").is_some_and(|p| p.names().contains(&"n.txt"))
            });
            let pt = row_pt(&mut host, 1, "n.txt", false);
            click_pt(&mut host, pt);
            assert_eq!(tab_labels(&host), vec!["a", "other"]);

            let pb = row_pt(&mut host, 0, "b", false);
            click_pt(&mut host, pb);
            let rej = source.0.take().unwrap();
            assert_eq!(host.app().title(), "a — Strata");
            rej(Err(LocationValidationError::Inaccessible));
            idle(&mut host);
            assert!(
                host.app().title() == "p — Strata"
                    && shell::tabs::located(host.app(), first) == Some(parent)
            );
            esc(&mut host);
            for _ in 0..30 {
                let _ = host.step_virtual(1.0 / 60.0);
            }
            idle(&mut host);
            assert_eq!(tab_labels(&host), vec!["p", "other"]);

            let ai = row_pt(&mut host, 0, "a", true);
            click_pt(&mut host, ai);
            let pb = row_pt(&mut host, 0, "b", false);
            click_pt(&mut host, pb);
            let acc = source.0.take().unwrap();
            assert_eq!(host.app().title(), "a — Strata");
            acc(Ok(()));
            wait(&mut host, "b", |s| s.pane("b").is_some());
            assert!(host.app().title() == "b — Strata" && tab_labels(&host) == vec!["b", "other"]);
        },
    );
}
