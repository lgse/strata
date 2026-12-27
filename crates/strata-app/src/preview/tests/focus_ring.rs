// SPDX-License-Identifier: MIT

use std::path::Path;

use strata_components::{collection::element::CollectionState, contract::EntrySource};
use strata_core::model::Location;
use strata_fs::services::{ArchiveDirectory, ArchiveNode, ArchivePreviewTree};

use super::*;
use crate::{
    App,
    host::offscreen::Offscreen,
    preview::{self, archive::ARCHIVE_KEY, viewer::Viewer},
    shell,
    test_support::view::hosted_with,
};

const MODULE: &str = "preview::tests::focus_ring";

#[derive(Clone, Copy, Debug)]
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
    fn coll(self, a: &App) -> &CollectionState {
        match self {
            Self::Columns => a.columns.collection(0).unwrap(),
            Self::List => a.list.single.pane.collection(),
            Self::Icons => a.icons.single.pane.collection(),
        }
    }
    fn has_two(self, a: &App) -> bool {
        match self {
            Self::Columns => a.columns.listing(0).is_some_and(|l| l.len() == 2),
            Self::List => a.list.single.pane.listing().is_some_and(|l| l.len() == 2),
            Self::Icons => a.icons.single.pane.listing().is_some_and(|l| l.len() == 2),
        }
    }
}

fn sample_archive() -> ArchivePreviewTree {
    ArchivePreviewTree {
        root: ArchiveDirectory {
            name: String::new(),
            children: vec![ArchiveNode::Directory(ArchiveDirectory {
                name: "inner".into(),
                children: vec![ArchiveNode::File {
                    name: "nested.txt".into(),
                    size: 12,
                }],
            })],
        },
        file_count: 1,
    }
}
fn open_folder(h: &mut Offscreen, kind: ViewKind, path: &Path) {
    h.app().open(Location::local(path));
    wait_until(h, |h| kind.has_two(h.app()));
    h.runtime()
        .update(|a, tx| tx.focus(shell::view_focus(a).unwrap().to_owned(), true));
    while h.turn() {}
}
fn wait_focused(h: &mut Offscreen, exp: &str) {
    wait_until(h, |h| focused_key(h).as_deref() == Some(exp));
}
fn row_rect(h: &mut Offscreen, scope: &str, name: &str) -> [f32; 4] {
    h.runtime()
        .elements()
        .into_iter()
        .find(|e| {
            !e.exiting
                && e.label.as_deref() == Some(name)
                && e.key.as_deref().is_some_and(|k| k.starts_with("row-"))
                && e.path.split('/').any(|s| s == scope)
        })
        .unwrap()
        .rect
}
fn paints_outline(h: &mut Offscreen, [rx, ry, rw, rh]: [f32; 4], min_w: f32) -> bool {
    let rt = h.runtime();
    rt.instances().iter().any(|i| {
        // Rune keeps a scroll view's instances relative to its content.
        let node = rt.spatial_nodes().get(usize::from(i.spatial_id()));
        let [dx, dy] = node.map_or([0.0; 2], |n| n.offset);
        let (x, y) = (i.rect[0] + dx, i.rect[1] + dy);
        i.kind() == Some(rune::render::Kind::Rect)
            && i.params[0] >= min_w
            && i.fill[3] == 0.0
            && i.border[3] > 0.5
            && x >= rx - 1.0
            && y >= ry - 1.0
            && x + i.rect[2] <= rx + rw + 1.0
            && y + i.rect[3] <= ry + rh + 1.0
    })
}
fn archive_coll(a: &App) -> &CollectionState {
    match &a.preview.viewer {
        Viewer::Archive(s) => &s.coll,
        _ => panic!("archive"),
    }
}
fn assert_ring(h: &mut Offscreen, kind: ViewKind, name: &str, min_w: f32, exp: bool) {
    let r = row_rect(h, kind.mode(), name);
    assert_eq!(
        (
            kind.coll(h.app()).cursor_shown(),
            paints_outline(h, r, min_w)
        ),
        (exp, exp)
    );
}

#[test]
fn listings_clear_focus_ring_for_preview_and_chrome_and_restore_on_return() {
    for (kind, min_w) in [
        (ViewKind::Columns, 0.9),
        (ViewKind::List, 0.9),
        (ViewKind::Icons, 1.5),
    ] {
        hosted_with(
            MODULE,
            kind.mode(),
            "tenxer_mode = true\n".into(),
            "listings_clear_focus_ring_for_preview_and_chrome_and_restore_on_return",
            |mut h| {
                let dir = tempfile::tempdir().unwrap();
                std::fs::write(dir.path().join("alpha.txt"), "hello\n").unwrap();
                std::fs::write(dir.path().join("sample.zip"), b"PK\x03\x04fixture").unwrap();
                open_folder(&mut h, kind, dir.path());

                if !matches!(kind, ViewKind::Icons) {
                    ch(&mut h, "j");
                    ch(&mut h, "k");
                    assert_ring(&mut h, kind, "alpha.txt", min_w, true);

                    // Armed handoff with Empty viewer suppresses ring then restores on expiry.
                    h.runtime().update(|a, tx| {
                        a.preview.enabled = true;
                        a.preview.drawer.open(&a.look, tx);
                        a.preview.viewer = Viewer::Empty;
                        preview::arm_focus_handoff(a, tx);
                    });
                    h.runtime().frame(0.0);
                    assert!(preview::owns_focus(h.app()) && !kind.coll(h.app()).cursor_shown());
                    while h.turn() {}
                    assert!(
                        !preview::owns_focus(h.app())
                            && focused_key(&h).as_deref() == Some(kind.mode())
                    );
                    assert_ring(&mut h, kind, "alpha.txt", min_w, true);

                    ch(&mut h, "l");
                    wait_until(&mut h, |h| {
                        preview::owns_focus(h.app())
                            && focused_key(h).as_deref() != Some(kind.mode())
                    });
                    assert_ring(&mut h, kind, "alpha.txt", min_w, false);
                    ch(&mut h, "h");
                    wait_focused(&mut h, kind.mode());
                    assert_ring(&mut h, kind, "alpha.txt", min_w, true);
                    ch(&mut h, "j");
                } else {
                    ch(&mut h, "l");
                    esc(&mut h);
                    assert_ring(&mut h, kind, "sample.zip", min_w, true);
                }

                // Archive preview swaps ring between listing and archive `inner/`; chrome clears & restores.
                h.runtime()
                    .update(|a, tx| preview::show_archive_tree_for_test(a, sample_archive(), tx));
                wait_focused(&mut h, ARCHIVE_KEY);
                assert_ring(&mut h, kind, "sample.zip", min_w, false);
                let inner = row_rect(&mut h, ARCHIVE_KEY, "inner/");
                assert!(archive_coll(h.app()).cursor_shown() && paints_outline(&mut h, inner, 0.9));

                if matches!(kind, ViewKind::Icons) {
                    esc(&mut h);
                } else {
                    ch(&mut h, "h");
                }
                wait_focused(&mut h, kind.mode());
                assert_ring(&mut h, kind, "sample.zip", min_w, true);
                if !matches!(kind, ViewKind::Icons) {
                    let inner = row_rect(&mut h, ARCHIVE_KEY, "inner/");
                    assert!(
                        !archive_coll(h.app()).cursor_shown()
                            && !paints_outline(&mut h, inner, 0.9)
                    );
                }

                focus_key(&mut h, "sidebar-place-home");
                wait_focused(&mut h, "sidebar-place-home");
                assert_ring(&mut h, kind, "sample.zip", min_w, false);
                focus_key(&mut h, kind.mode());
                wait_focused(&mut h, kind.mode());
                assert_ring(&mut h, kind, "sample.zip", min_w, true);
            },
        );
    }
}
