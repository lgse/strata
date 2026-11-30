// SPDX-License-Identifier: MIT

use std::path::Path;

use rune::{Key, KeyEvent, Mods, Tx};
use strata_components::{collection::element::CollectionState, contract::EntrySource};
use strata_core::model::Location;
use strata_fs::services::{ArchiveDirectory, ArchiveNode, ArchivePreviewTree};

use crate::{
    App,
    host::offscreen::Offscreen,
    preview::{self, archive::ARCHIVE_KEY, viewer::Viewer},
    shell,
    test_support::{
        PATIENCE,
        view::{hosted_with, press},
    },
};

const MODULE: &str = "preview::tests::focus_ring";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ViewKind {
    Columns,
    List,
    Icons,
}

impl ViewKind {
    fn mode(self) -> &'static str {
        match self {
            Self::Columns => "columns",
            Self::List => "list",
            Self::Icons => "icons",
        }
    }

    fn key(self) -> &'static str {
        self.mode()
    }

    fn collection(self, app: &App) -> &CollectionState {
        match self {
            Self::Columns => app.columns.collection(0).expect("column 0 collection"),
            Self::List => app.list.single.pane.collection(),
            Self::Icons => app.icons.single.pane.collection(),
        }
    }
}

fn fixture_folder() -> tempfile::TempDir {
    let dir = tempfile::tempdir().expect("fixture folder");
    std::fs::write(dir.path().join("alpha.txt"), "hello strata\nsecond line\n").expect("alpha.txt");
    std::fs::write(dir.path().join("sample.zip"), b"PK\x03\x04fixture").expect("sample.zip");
    dir
}

fn sample_archive_tree() -> ArchivePreviewTree {
    ArchivePreviewTree {
        root: ArchiveDirectory {
            name: String::new(),
            children: vec![
                ArchiveNode::Directory(ArchiveDirectory {
                    name: "inner".to_owned(),
                    children: vec![ArchiveNode::File {
                        name: "nested.txt".to_owned(),
                        size: 12,
                    }],
                }),
                ArchiveNode::File {
                    name: "readme.txt".to_owned(),
                    size: 5,
                },
            ],
        },
        file_count: 2,
    }
}

fn open_folder(host: &mut Offscreen, kind: ViewKind, path: &Path) {
    host.app().open(Location::local(path));
    let listed = host.run_until(PATIENCE, |h| match kind {
        ViewKind::Columns => h
            .app()
            .columns
            .listing(0)
            .is_some_and(|listing| listing.len() == 2),
        ViewKind::List => h
            .app()
            .list
            .single
            .pane
            .listing()
            .is_some_and(|listing| listing.len() == 2),
        ViewKind::Icons => h
            .app()
            .icons
            .single
            .pane
            .listing()
            .is_some_and(|listing| listing.len() == 2),
    });
    assert!(listed, "{kind:?}: fixture folder was not listed");
    while host.turn() {}
    host.runtime().update(|app: &mut App, tx: &mut Tx| {
        let view = shell::view_focus(app).expect("view focus").to_owned();
        tx.focus(view, true);
    });
    while host.turn() {}
}

fn focused_key(host: &Offscreen) -> Option<String> {
    host.elements()
        .into_iter()
        .find(|el| el.focused && !el.exiting)
        .and_then(|el| el.key)
}

fn wait_focused(host: &mut Offscreen, expected: &str) {
    let ok = host.run_until(PATIENCE, |h| focused_key(h).as_deref() == Some(expected));
    assert!(
        ok,
        "expected focus on `{expected}`, got {:?}",
        focused_key(host)
    );
    while host.turn() {}
}

fn row_key_under(host: &mut Offscreen, ancestor_key: &str, entry_name: &str) -> [f32; 4] {
    host.runtime()
        .elements()
        .into_iter()
        .find(|el| {
            !el.exiting
                && el.label.as_deref() == Some(entry_name)
                && el.key.as_deref().is_some_and(|k| k.starts_with("row-"))
                && el.path.split('/').any(|seg| seg == ancestor_key)
        })
        .unwrap_or_else(|| panic!("missing mounted row `{entry_name}` under `{ancestor_key}`"))
        .rect
}

fn paints_outline_in_rect(host: &mut Offscreen, rect: [f32; 4], min_width: f32) -> bool {
    let [rx, ry, rw, rh] = rect;
    host.runtime().instances.iter().any(|inst| {
        inst.params[1] == rune::render::KIND_RECT
            && inst.params[0] >= min_width
            && inst.fill[3] == 0.0
            && inst.border[3] > 0.5
            && inst.rect[0] >= rx - 1.0
            && inst.rect[1] >= ry - 1.0
            && inst.rect[0] + inst.rect[2] <= rx + rw + 1.0
            && inst.rect[1] + inst.rect[3] <= ry + rh + 1.0
    })
}

fn archive_collection(app: &App) -> &CollectionState {
    match &app.preview.viewer {
        Viewer::Archive(state) => &state.coll,
        _ => panic!("expected archive viewer"),
    }
}

fn assert_row_listing_preview_focus_ring(kind: ViewKind, name: &str) {
    hosted_with(
        MODULE,
        kind.mode(),
        "tenxer_mode = true\n".to_owned(),
        name,
        |mut host| {
            let dir = fixture_folder();
            open_folder(&mut host, kind, dir.path());

            // Enter keyboard mode on `alpha.txt` while the listing owns focus.
            press(&mut host, Key::Text("j".to_owned()), Mods::default());
            press(&mut host, Key::Text("k".to_owned()), Mods::default());
            assert_eq!(focused_key(&host).as_deref(), Some(kind.key()));
            assert!(
                kind.collection(host.app()).cursor_shown(),
                "{kind:?}: focused listing must show cursor ring"
            );
            let alpha_rect = row_key_under(&mut host, kind.key(), "alpha.txt");
            assert!(
                paints_outline_in_rect(&mut host, alpha_rect, 0.9),
                "{kind:?}: focused alpha.txt row must paint focus ring"
            );

            // Press `l` to hand keyboard ownership to the text preview: listing ring clears.
            press(&mut host, Key::Text("l".to_owned()), Mods::default());
            let preview_owned = host.run_until(PATIENCE, |h| {
                preview::owns_focus(h.app()) && focused_key(h).as_deref() != Some(kind.key())
            });
            assert!(
                preview_owned,
                "{kind:?}: preview should take focus after `l` on alpha.txt (focused={:?})",
                focused_key(&host)
            );
            while host.turn() {}
            assert!(
                !kind.collection(host.app()).cursor_shown(),
                "{kind:?}: unfocused listing must not keep cursor_shown while text preview owns focus"
            );
            let alpha_rect = row_key_under(&mut host, kind.key(), "alpha.txt");
            assert!(
                !paints_outline_in_rect(&mut host, alpha_rect, 0.9),
                "{kind:?}: unfocused alpha.txt row must not paint focus ring while text preview owns focus"
            );

            // Press `h` to return keyboard ownership to the listing: focus ring returns immediately.
            press(&mut host, Key::Text("h".to_owned()), Mods::default());
            wait_focused(&mut host, kind.key());
            assert!(
                kind.collection(host.app()).cursor_shown(),
                "{kind:?}: returning with `h` must restore cursor_shown"
            );
            let alpha_rect = row_key_under(&mut host, kind.key(), "alpha.txt");
            assert!(
                paints_outline_in_rect(&mut host, alpha_rect, 0.9),
                "{kind:?}: returning with `h` must repaint focus ring on alpha.txt"
            );

            // Move to `sample.zip` and hand focus to an interactive archive preview:
            // listing row must NOT paint a focus ring, while archive's `inner/` row DOES.
            press(&mut host, Key::Text("j".to_owned()), Mods::default());
            assert!(kind.collection(host.app()).cursor_shown());
            host.runtime().update(|app: &mut App, tx: &mut Tx| {
                preview::show_archive_tree_for_test(app, sample_archive_tree(), tx);
            });
            while host.turn() {}
            wait_focused(&mut host, ARCHIVE_KEY);

            assert!(
                !kind.collection(host.app()).cursor_shown(),
                "{kind:?}: listing must not keep cursor_shown while archive preview owns focus"
            );
            let zip_rect = row_key_under(&mut host, kind.key(), "sample.zip");
            assert!(
                !paints_outline_in_rect(&mut host, zip_rect, 0.9),
                "{kind:?}: sample.zip must not paint a competing focus ring while archive preview owns focus"
            );
            assert!(
                archive_collection(host.app()).cursor_shown(),
                "{kind:?}: focused archive preview must show cursor ring"
            );
            let inner_rect = row_key_under(&mut host, ARCHIVE_KEY, "inner/");
            assert!(
                paints_outline_in_rect(&mut host, inner_rect, 0.9),
                "{kind:?}: focused archive row `inner/` must paint focus ring"
            );

            // Returning from archive preview (`h`) restores listing ring and clears archive ring.
            press(&mut host, Key::Text("h".to_owned()), Mods::default());
            wait_focused(&mut host, kind.key());
            assert!(
                kind.collection(host.app()).cursor_shown(),
                "{kind:?}: leaving archive preview with `h` must restore listing cursor_shown"
            );
            let zip_rect = row_key_under(&mut host, kind.key(), "sample.zip");
            assert!(
                paints_outline_in_rect(&mut host, zip_rect, 0.9),
                "{kind:?}: leaving archive preview must repaint focus ring on sample.zip"
            );
            assert!(
                !archive_collection(host.app()).cursor_shown(),
                "{kind:?}: unfocused archive preview must clear cursor_shown"
            );
            let inner_rect = row_key_under(&mut host, ARCHIVE_KEY, "inner/");
            assert!(
                !paints_outline_in_rect(&mut host, inner_rect, 0.9),
                "{kind:?}: unfocused archive row `inner/` must clear focus ring"
            );

            // Moving focus to the sidebar or header clears the listing ring; returning restores it.
            for target in ["sidebar-place-home", "header-settings"] {
                host.runtime().update(move |_: &mut App, tx: &mut Tx| {
                    tx.focus(target, true);
                });
                while host.turn() {}
                wait_focused(&mut host, target);
                assert!(
                    !kind.collection(host.app()).cursor_shown(),
                    "{kind:?}: focusing `{target}` must clear listing cursor_shown"
                );
                let zip_rect = row_key_under(&mut host, kind.key(), "sample.zip");
                assert!(
                    !paints_outline_in_rect(&mut host, zip_rect, 0.9),
                    "{kind:?}: focusing `{target}` must hide listing focus ring"
                );

                host.runtime().update(move |_: &mut App, tx: &mut Tx| {
                    tx.focus(kind.key(), true);
                });
                while host.turn() {}
                wait_focused(&mut host, kind.key());
                assert!(
                    kind.collection(host.app()).cursor_shown(),
                    "{kind:?}: refocusing listing after `{target}` must restore cursor_shown"
                );
                let zip_rect = row_key_under(&mut host, kind.key(), "sample.zip");
                assert!(
                    paints_outline_in_rect(&mut host, zip_rect, 0.9),
                    "{kind:?}: refocusing listing after `{target}` must restore focus ring"
                );
            }

            // Escape closes preview and keeps listing focus ring visible.
            host.runtime().key(KeyEvent {
                key: Key::Escape,
                mods: Mods::default(),
            });
            while host.turn() {}
            wait_focused(&mut host, kind.key());
            assert!(kind.collection(host.app()).cursor_shown());
        },
    );
}

#[test]
fn columns_listing_focus_ring_clears_when_preview_or_chrome_owns_focus() {
    assert_row_listing_preview_focus_ring(
        ViewKind::Columns,
        "columns_listing_focus_ring_clears_when_preview_or_chrome_owns_focus",
    );
}

#[test]
fn list_listing_focus_ring_clears_when_preview_or_chrome_owns_focus() {
    assert_row_listing_preview_focus_ring(
        ViewKind::List,
        "list_listing_focus_ring_clears_when_preview_or_chrome_owns_focus",
    );
}

#[test]
fn icons_listing_focus_ring_clears_when_preview_or_chrome_owns_focus() {
    hosted_with(
        MODULE,
        ViewKind::Icons.mode(),
        "tenxer_mode = true\n".to_owned(),
        "icons_listing_focus_ring_clears_when_preview_or_chrome_owns_focus",
        |mut host| {
            let dir = fixture_folder();
            open_folder(&mut host, ViewKind::Icons, dir.path());

            // Enter keyboard mode on `sample.zip` tile (clear selection so only the 2px focus ring draws).
            press(&mut host, Key::Text("l".to_owned()), Mods::default());
            press(&mut host, Key::Escape, Mods::default());
            assert_eq!(focused_key(&host).as_deref(), Some("icons"));
            assert!(ViewKind::Icons.collection(host.app()).cursor_shown());
            let zip_rect = row_key_under(&mut host, "icons", "sample.zip");
            assert!(
                paints_outline_in_rect(&mut host, zip_rect, 1.5),
                "focused Icons tile must paint 2px focus ring"
            );

            // Hand focus to archive preview: Icons tile clears its 2px ring while archive row paints its ring.
            host.runtime().update(|app: &mut App, tx: &mut Tx| {
                preview::show_archive_tree_for_test(app, sample_archive_tree(), tx);
            });
            while host.turn() {}
            wait_focused(&mut host, ARCHIVE_KEY);
            assert!(!ViewKind::Icons.collection(host.app()).cursor_shown());
            let zip_rect = row_key_under(&mut host, "icons", "sample.zip");
            assert!(
                !paints_outline_in_rect(&mut host, zip_rect, 1.5),
                "unfocused Icons tile must not paint 2px focus ring while archive preview owns focus"
            );
            assert!(archive_collection(host.app()).cursor_shown());
            let inner_rect = row_key_under(&mut host, ARCHIVE_KEY, "inner/");
            assert!(
                paints_outline_in_rect(&mut host, inner_rect, 0.9),
                "focused archive row must paint focus ring"
            );

            // Escape closes preview and restores focus and 2px focus ring on Icons tile.
            press(&mut host, Key::Escape, Mods::default());
            wait_focused(&mut host, "icons");
            assert!(ViewKind::Icons.collection(host.app()).cursor_shown());
            let zip_rect = row_key_under(&mut host, "icons", "sample.zip");
            assert!(
                paints_outline_in_rect(&mut host, zip_rect, 1.5),
                "returning with Escape must restore 2px focus ring on Icons tile"
            );

            // Focusing sidebar clears Icons tile ring; returning focus restores it.
            host.runtime().update(|_: &mut App, tx: &mut Tx| {
                tx.focus("sidebar-place-home", true);
            });
            while host.turn() {}
            wait_focused(&mut host, "sidebar-place-home");
            assert!(!ViewKind::Icons.collection(host.app()).cursor_shown());
            let zip_rect = row_key_under(&mut host, "icons", "sample.zip");
            assert!(!paints_outline_in_rect(&mut host, zip_rect, 1.5));

            host.runtime().update(|_: &mut App, tx: &mut Tx| {
                tx.focus("icons", true);
            });
            while host.turn() {}
            wait_focused(&mut host, "icons");
            assert!(ViewKind::Icons.collection(host.app()).cursor_shown());
            let zip_rect = row_key_under(&mut host, "icons", "sample.zip");
            assert!(paints_outline_in_rect(&mut host, zip_rect, 1.5));
        },
    );
}

fn assert_expired_preview_handoff_restores_listing_ring(kind: ViewKind, name: &str) {
    hosted_with(
        MODULE,
        kind.mode(),
        "tenxer_mode = true\n".to_owned(),
        name,
        |mut host| {
            let dir = fixture_folder();
            open_folder(&mut host, kind, dir.path());

            // Enter keyboard mode on `alpha.txt` while the listing owns focus.
            press(&mut host, Key::Text("j".to_owned()), Mods::default());
            press(&mut host, Key::Text("k".to_owned()), Mods::default());
            assert_eq!(focused_key(&host).as_deref(), Some(kind.key()));
            assert!(kind.collection(host.app()).cursor_shown());
            let alpha_rect = row_key_under(&mut host, kind.key(), "alpha.txt");
            assert!(paints_outline_in_rect(&mut host, alpha_rect, 0.9));

            // Open the drawer with an unfocusable empty viewer and arm a focus handoff
            // while Rune focus stays on the listing.
            host.runtime().update(|app: &mut App, tx: &mut Tx| {
                app.preview.enabled = true;
                app.preview.drawer.open(&app.look, tx);
                app.preview.viewer = Viewer::Empty;
                preview::arm_focus_handoff(app, tx);
            });
            host.runtime().frame(0.0);
            assert!(
                preview::owns_focus(host.app()),
                "{kind:?}: armed handoff initially claims preview focus ownership"
            );
            assert!(
                !kind.collection(host.app()).cursor_shown(),
                "{kind:?}: listing suppresses cursor ring while preview handoff is armed"
            );

            // Let the armed handoff expire naturally without any extra user input.
            while host.turn() {}
            assert!(
                !preview::owns_focus(host.app()),
                "{kind:?}: expired handoff must clear preview focus ownership"
            );
            assert_eq!(
                focused_key(&host).as_deref(),
                Some(kind.key()),
                "{kind:?}: focus remained on listing throughout expired handoff"
            );
            assert!(
                kind.collection(host.app()).cursor_shown(),
                "{kind:?}: listing must restore cursor_shown immediately when handoff expires"
            );
            let alpha_rect = row_key_under(&mut host, kind.key(), "alpha.txt");
            assert!(
                paints_outline_in_rect(&mut host, alpha_rect, 0.9),
                "{kind:?}: listing must repaint focus outline immediately when handoff expires"
            );
        },
    );
}

#[test]
fn expired_preview_handoff_restores_columns_focus_ring_without_extra_input() {
    assert_expired_preview_handoff_restores_listing_ring(
        ViewKind::Columns,
        "expired_preview_handoff_restores_columns_focus_ring_without_extra_input",
    );
}

#[test]
fn expired_preview_handoff_restores_list_focus_ring_without_extra_input() {
    assert_expired_preview_handoff_restores_listing_ring(
        ViewKind::List,
        "expired_preview_handoff_restores_list_focus_ring_without_extra_input",
    );
}
