// SPDX-License-Identifier: MIT

use std::path::Path;

use rune::{Key, KeyEvent, Mods};
use strata_core::model::{FileEntry, Location, MetadataValue};
use strata_fs::services::{
    ArchiveDirectory, ArchiveNode, ArchivePreviewTree, INCORRECT_ARCHIVE_PASSWORD, Preview,
    PreviewContent, PreviewEvent, PreviewRequestId,
};

use super::ARCHIVE_KEY;
use crate::{
    commands::Holds,
    host::offscreen::Offscreen,
    preview::{
        load,
        tests::{file_entry, focused_key, has_element_key, key, set_prefs},
        viewer::Viewer,
    },
    shell,
    slots::Part as _,
    test_support::{PATIENCE, fixture, send_key, view},
};

macro_rules! archive_test {
    ($name:ident, |$h:ident| $body:block) => {
        #[test]
        fn $name() {
            crate::test_support::hosted("preview::archive::tests", stringify!($name), |mut $h| {
                $body
            });
        }
    };
}

fn archive_entry(dir: &Path, name: &str) -> FileEntry {
    let path = dir.join(name);
    std::fs::write(&path, b"PK\x03\x04fixture").unwrap();
    FileEntry {
        size: MetadataValue::Known(128),
        ..file_entry(path)
    }
}
fn sample_tree() -> ArchivePreviewTree {
    ArchivePreviewTree {
        root: ArchiveDirectory {
            name: String::new(),
            children: vec![
                ArchiveNode::Directory(ArchiveDirectory {
                    name: "docs".into(),
                    children: vec![ArchiveNode::File {
                        name: "inside.txt".into(),
                        size: 6,
                    }],
                }),
                ArchiveNode::File {
                    name: "top.txt".into(),
                    size: 3,
                },
            ],
        },
        file_count: 2,
    }
}
fn press_raw(h: &mut Offscreen, k: Key) {
    send_key(
        h,
        KeyEvent {
            key: k,
            mods: Mods::default(),
        },
    );
    h.runtime().frame(1.0 / 60.0);
}

fn setup_archive(h: &mut Offscreen, name: &str) -> (tempfile::TempDir, FileEntry) {
    let dir = fixture();
    let entry = archive_entry(dir.path(), name);
    h.app().open(Location::local(dir.path()));
    assert!(h.run_until(PATIENCE, |h| {
        h.app().browser().column_entry_counts(0).is_some()
    }));
    while h.turn() {}
    let loc = entry.location.clone();
    h.runtime().update(move |a, tx| {
        shell::saved(a).change(|s| s.single_click_previews = false);
        a.columns.refresh_mirror_preferences(shell::preferences(a));
        (shell::shown_view(a).unwrap().rows.select_only)(a, (0, shell::id_of(a, &loc)), tx);
        shell::publish(a);
        tx.focus(shell::view_focus(a).unwrap().to_owned(), true);
    });
    while h.turn() {}
    (dir, entry)
}
fn deliver(
    h: &mut Offscreen,
    drain: bool,
    f: impl FnOnce(PreviewRequestId) -> PreviewEvent + 'static,
) {
    h.runtime().update(move |a, tx| {
        let req = a.preview.loader.current_request.unwrap();
        load::on_event(a, req, f(req), tx);
    });
    if drain {
        while h.turn() {}
    }
}

archive_test!(archive_tree_navigation_space_a11y_and_tenxer_guards, |h| {
    let (_dir, entry) = setup_archive(&mut h, "bundle.zip");
    let ind = strata_components::columns::keys::indicator(&h.app().columns.list_keys()[0]);

    // 1. Enter focuses archive tree, exposes a11y name, Right/Left navigate & return.
    press_raw(&mut h, Key::Enter);
    let e1 = entry.clone();
    deliver(&mut h, true, move |req| {
        PreviewEvent::Ready(Preview {
            request_id: req,
            entry: e1,
            content_type: "application/zip".into(),
            content: PreviewContent::Archive {
                tree: sample_tree(),
            },
        })
    });
    assert!(
        focused_key(&h).as_deref() == Some(ARCHIVE_KEY)
            && matches!(&h.app().preview.viewer, Viewer::Archive(s) if !s.passive() && s.at_root())
    );
    let tree = h.tree();
    let lists = view::all(&tree, &|n| n["key"] == ARCHIVE_KEY);
    assert_eq!(
        (lists.len(), &lists[0]["role"], &lists[0]["name"]),
        (
            1,
            &serde_json::json!("list-box"),
            &serde_json::json!("Archive contents")
        )
    );

    key(&mut h, Key::Right);
    assert!(matches!(&h.app().preview.viewer, Viewer::Archive(s) if !s.at_root()));
    key(&mut h, Key::Left);
    assert!(matches!(&h.app().preview.viewer, Viewer::Archive(s) if s.at_root()));
    key(&mut h, Key::Left);
    assert!(focused_key(&h).as_deref() == Some(crate::columns::VIEW) && h.app().preview.enabled);

    // 2. Async ready suppresses column indicator on wake; Space closes; 10xer Space marks & Enter skips preview.
    h.runtime().update(move |a, tx| {
        a.preview.owns_focus = false;
        let req = PreviewRequestId(101);
        a.preview.loader.current_request = Some(req);
        a.preview.loader.focus_archive_request = Some(req);
        load::on_event(
            a,
            req,
            PreviewEvent::Ready(Preview {
                request_id: req,
                entry,
                content_type: "application/zip".into(),
                content: PreviewContent::Archive {
                    tree: sample_tree(),
                },
            }),
            tx,
        );
    });
    assert!(h.runtime().wake_deadline().is_some());
    h.runtime().frame(0.0);
    assert!(crate::preview::owns_focus(h.app()) && !has_element_key(&h, &ind));
    while h.turn() {}
    assert_eq!(focused_key(&h).as_deref(), Some(ARCHIVE_KEY));
    key(&mut h, Key::Text(" ".into()));
    assert!(!h.app().preview.enabled && focused_key(&h).as_deref() == Some(crate::columns::VIEW));

    set_prefs(&mut h, |s| s.tenxer_mode = true);
    let (cursor, marked) = (
        h.app().browser().focused_item().map(|(_, p, _)| p).unwrap(),
        h.app().browser().selected_positions(0),
    );
    press_raw(&mut h, Key::Text(" ".into()));
    assert!(h.app().preview.loader.current_request.is_none() && !h.app().preview.enabled);
    assert!(
        h.app().browser().selected_positions(0) != marked
            && h.app().browser().focused_item().map(|(_, p, _)| p) != Some(cursor)
    );
    while h.turn() {}
    key(&mut h, Key::Up);
    press_raw(&mut h, Key::Enter);
    assert!(h.app().preview.loader.current_request.is_none() && !h.app().preview.enabled);
});

archive_test!(
    archive_password_prompt_errors_reveal_tenxer_shift_tab_and_indicator,
    |h| {
        let (dir, first) = setup_archive(&mut h, "encrypted.zip");
        let second = archive_entry(dir.path(), "other.7z");
        let ind = strata_components::columns::keys::indicator(&h.app().columns.list_keys()[0]);
        let reveal = |h: &Offscreen| {
            let t = h.tree();
            let n = view::all(&t, &|n| n["key"] == "preview-archive-prompt-reveal")[0];
            (
                n["role"].as_str().map(str::to_owned),
                n["name"].as_str().map(str::to_owned),
            )
        };

        assert!(has_element_key(&h, &ind));
        press_raw(&mut h, Key::Right);
        let f1 = first.clone();
        deliver(&mut h, false, move |req| PreviewEvent::NeedsPassword {
            request_id: req,
            entry: f1,
        });
        h.runtime().frame(0.0);
        assert!(crate::preview::owns_focus(h.app()) && !has_element_key(&h, &ind));
        while h.turn() {}
        assert!(
            h.app().preview.viewer.is_prompt_focused()
                && h.app().preview.header.details.last().map(String::as_str) == Some("zip")
        );
        assert_eq!(
            (
                focused_key(&h).as_deref(),
                crate::preview::Preview::keyboard(h.app())
            ),
            (Some("input"), Some(Holds::Field))
        );
        assert_eq!(
            reveal(&h),
            (Some("button".into()), Some("Show password".into()))
        );

        // Wrong password clears field & sets error; reveal toggles & resets on switch; 10xer Shift+Tab leaves field.
        h.runtime().update(move |a, tx| {
            if let Viewer::ArchivePrompt(p) = &mut a.preview.viewer {
                p.edit.text = "wrong".into();
            }
            let req = PreviewRequestId(99);
            a.preview.loader.focus_archive_on_ready = true;
            a.preview.loader.current_request = Some(req);
            a.preview.loader.focus_archive_request = Some(req);
            load::on_event(
                a,
                req,
                PreviewEvent::Failed {
                    request_id: req,
                    entry: first,
                    message: INCORRECT_ARCHIVE_PASSWORD.into(),
                },
                tx,
            );
        });
        while h.turn() {}
        assert!(
            matches!(&h.app().preview.viewer, Viewer::ArchivePrompt(p) if p.edit.text.is_empty() && p.error().is_some())
        );

        key(&mut h, Key::Tab);
        assert_eq!(
            focused_key(&h).as_deref(),
            Some("preview-archive-prompt-reveal")
        );
        key(&mut h, Key::Text(" ".into()));
        assert_eq!(
            reveal(&h),
            (Some("button".into()), Some("Hide password".into()))
        );
        assert!(
            matches!(&h.app().preview.viewer, Viewer::ArchivePrompt(p) if p.is_revealed() && p.edit.is_secure() && p.edit.is_revealed())
        );

        let s2 = second.clone();
        h.runtime()
            .update(move |a, tx| crate::preview::session::show(a, s2, Some(0), tx));
        deliver(&mut h, true, move |req| PreviewEvent::NeedsPassword {
            request_id: req,
            entry: second,
        });
        assert_eq!(
            reveal(&h),
            (Some("button".into()), Some("Show password".into()))
        );
        assert!(matches!(&h.app().preview.viewer, Viewer::ArchivePrompt(p) if !p.is_revealed()));

        set_prefs(&mut h, |s| s.tenxer_mode = true);
        crate::preview::tests::press(
            &mut h,
            Key::Tab,
            Mods {
                shift: true,
                ..Mods::default()
            },
        );
        assert!(
            focused_key(&h).as_deref() == Some(crate::columns::VIEW)
                && matches!(h.app().preview.viewer, Viewer::ArchivePrompt(_))
        );
        key(&mut h, Key::Escape);
        assert!(
            !h.app().preview.enabled && focused_key(&h).as_deref() == Some(crate::columns::VIEW)
        );
    }
);
