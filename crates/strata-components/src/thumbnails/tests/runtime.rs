// SPDX-License-Identifier: MIT

use std::cell::Cell;
use std::rc::Rc;

use rune::{Cx, El, Env, Runtime, col, text};
use strata_kit::look::Look;

use super::{image, index, source};
use crate::collection::element::{Collection, CollectionState, RowMarks, Slot};
use crate::contract::{EntryId, EntryKind, EntrySource, LinkTarget, ListEntry, ListSource};
use crate::thumbnails::{GLYPH, SYMLINK, THUMB, ThumbnailStore, ViewerId, Viewport, icon_slot};

const DT: f64 = 1.0 / 120.0;

struct Host {
    src: ListSource,
    coll: CollectionState,
    look: Look,
    store: ThumbnailStore,
    viewer: ViewerId,
    views: Rc<Cell<usize>>,
    built: Rc<Cell<usize>>,
    dim: bool,
    cut: Vec<u64>,
}

impl Host {
    fn mount(n: usize, dim: bool, cut: Vec<u64>) -> Runtime<Self> {
        let mut store = ThumbnailStore::default();
        let viewer = store.viewer();
        let host = Self {
            src: source(n, &[5, 6]),
            coll: CollectionState::new(),
            look: Look::fallback(false),
            store,
            viewer,
            views: Rc::default(),
            built: Rc::default(),
            dim,
            cut,
        };
        let mut rt = Runtime::new(host, view, (400.0, 600.0), Env::new(false, 1.0));
        rt.frame(0.0);
        for _ in 0..20 {
            rt.frame(DT);
        }
        rt
    }

    fn serve(&mut self) -> usize {
        let mut n = 0;
        while let Some(r) = self.store.pop(0.0) {
            self.store.complete(r.ticket, image(r.step), 0.0);
            n += 1;
        }
        n
    }
}

fn view(s: &Host, _: &mut Cx<Host>) -> El {
    s.views.set(s.views.get() + 1);
    let built = s.built.clone();
    let step = super::Step::for_tile(&s.look, 32.0, 1.0);
    let slot = icon_slot(|s: &Host| &s.store, step, 32.0);
    let slot = if s.dim { slot.dim_files() } else { slot };
    col().size(400.0, 600.0).child(
        Collection::new(
            "list",
            |s: &Host| (&s.src, &s.coll),
            |s: &mut Host| (&s.src, &mut s.coll),
            |s: &Host| &s.look,
            |_: &Host| 1,
        )
        .row_height(|_, _| 40.0)
        .icon(slot)
        .marks(|s: &Host, id| RowMarks {
            cut: s.cut.contains(&id.get()),
            ..RowMarks::default()
        })
        .label(Slot::pure(move |_: &Host, rcx| {
            built.set(built.get() + 1);
            text(rcx.entry.name.to_owned())
        }))
        .on_visible(move |s: &mut Host, r| {
            s.store
                .sync(s.viewer, &s.src, Viewport::new(r, step).listing(1))
        })
        .build(s),
    )
}

fn by_key(rt: &Runtime<Host>, key: &str) -> Vec<(u64, f32)> {
    rt.elements()
        .into_iter()
        .filter(|e| !e.exiting && e.key.as_deref() == Some(key))
        .filter_map(|e| {
            let row = e
                .path
                .split('/')
                .find_map(|p| p.strip_prefix("row-"))?
                .parse()
                .ok()?;
            Some((row, e.opacity))
        })
        .collect()
}

#[test]
fn thumbnails_land_without_commits_toggle_and_dim_rules() {
    // Landing during scroll incurs zero extra commits, view runs, or row builds.
    let scroll = |serve: bool| {
        let mut rt = Host::mount(5000, false, Vec::new());
        let (c, v, b) = (rt.stats.commits, rt.state.views.get(), rt.state.built.get());
        let mut landed = 0;
        for _ in 0..240 {
            rt.wheel(200.0, 300.0, -30.0);
            if serve {
                landed += rt.state.serve();
            }
            rt.frame(DT);
        }
        (
            rt.stats.commits - c,
            rt.state.views.get() - v,
            rt.state.built.get() - b,
            landed,
        )
    };
    let (c, v, b, landed) = scroll(true);
    let (bc, bv, bb, _) = scroll(false);
    assert!(landed > 100 && v == 0 && (c, v, b) == (bc, bv, bb));

    // Still list fades icons with zero rebuilds; toggle off/on keeps cache; dimmed slot dims files only.
    let mut rt = Host::mount(200, true, vec![3]);
    let dimmed = strata_kit::slots::collection::file_icon_opacity(&rt.state.look);
    let cut = strata_kit::slots::collection::cut_opacity(&rt.state.look);
    let icons = by_key(&rt, GLYPH);
    assert!(!icons.is_empty());
    for (id, op) in icons {
        let want = match id {
            3 => cut,
            6 | 7 => 1.0,
            _ => dimmed,
        };
        assert_eq!(op, want);
    }

    let (v, b, shown) = (
        rt.state.views.get(),
        rt.state.built.get(),
        rt.state.coll.visible_range(),
    );
    rt.state.serve();
    rt.frame(DT);
    rt.frame(DT);
    assert_eq!((rt.state.views.get(), rt.state.built.get()), (v, b));
    for i in shown {
        match rt.state.src.entry(i).thumbnail {
            Some(k) => {
                let t = rt.state.store.thumb(k);
                assert!(t.icon_alpha().get() == 0.0 && t.pixels().size().0 > 0 && index(k) == i);
            }
            None => assert!(i == 5 || i == 6),
        }
    }
    let thumbs = by_key(&rt, THUMB);
    assert!(
        !thumbs.is_empty()
            && thumbs
                .iter()
                .all(|&(id, op)| op == if id == 3 { cut } else { 1.0 })
    );

    let v = rt.state.views.get();
    rt.update(|s, _| assert!(s.store.set_enabled(false)));
    rt.frame(DT);
    rt.frame(DT);
    assert_eq!((by_key(&rt, THUMB).len(), rt.state.views.get()), (0, v + 1));
    rt.update(|s, _| assert!(s.store.set_enabled(true)));
    rt.frame(DT);
    assert_eq!(
        (by_key(&rt, THUMB).len(), rt.state.serve()),
        (thumbs.len(), 0)
    );
}

#[test]
fn symbolic_links_wear_a_corner_emblem_that_dims_with_hidden_entries() {
    let mut store = ThumbnailStore::default();
    let viewer = store.viewer();
    let entries = vec![
        ListEntry::new(EntryId::new(1), "notes.txt", EntryKind::File, "file"),
        ListEntry::new(
            EntryId::new(2),
            "notes-link.txt",
            EntryKind::Symlink(LinkTarget::File),
            "file",
        ),
        ListEntry::new(
            EntryId::new(3),
            "photos",
            EntryKind::Symlink(LinkTarget::Folder),
            "folder",
        ),
        ListEntry::new(
            EntryId::new(4),
            "gone",
            EntryKind::Symlink(LinkTarget::Broken),
            "file",
        ),
        {
            let mut hidden = ListEntry::new(
                EntryId::new(5),
                ".hidden-link",
                EntryKind::Symlink(LinkTarget::File),
                "file",
            );
            hidden.hidden = true;
            hidden
        },
    ];
    let host = Host {
        src: ListSource::new(entries),
        coll: CollectionState::new(),
        look: Look::fallback(false),
        store,
        viewer,
        views: Rc::default(),
        built: Rc::default(),
        dim: false,
        cut: Vec::new(),
    };
    let mut rt = Runtime::new(host, view, (400.0, 400.0), Env::new(false, 1.0));
    rt.frame(0.0);
    for _ in 0..20 {
        rt.frame(DT);
    }

    let hidden = strata_kit::slots::collection::hidden_opacity(&rt.state.look);
    let mut emblems = by_key(&rt, SYMLINK);
    emblems.sort_by_key(|(id, _)| *id);
    assert_eq!(
        emblems.iter().map(|(id, _)| *id).collect::<Vec<_>>(),
        vec![2, 3, 4, 5]
    );
    for (id, op) in emblems {
        let want = if id == 5 { hidden } else { 1.0 };
        assert!(
            (op - want).abs() < 1e-4,
            "link emblem row {id}: got {op}, want {want}"
        );
    }
}

#[test]
fn hidden_entries_dim_icons_and_thumbnails_without_double_dimming() {
    let mut store = ThumbnailStore::default();
    let viewer = store.viewer();
    let entries = vec![
        {
            let mut e = crate::contract::ListEntry::new(
                crate::contract::EntryId::new(1),
                "visible.png",
                crate::contract::EntryKind::File,
                "file_image",
            );
            e.thumbnail = Some(crate::contract::ThumbKey::new(101));
            e
        },
        {
            let mut e = crate::contract::ListEntry::new(
                crate::contract::EntryId::new(2),
                ".hidden.png",
                crate::contract::EntryKind::File,
                "file_image",
            );
            e.thumbnail = Some(crate::contract::ThumbKey::new(102));
            e.hidden = true;
            e
        },
        {
            let mut e = crate::contract::ListEntry::new(
                crate::contract::EntryId::new(3),
                ".hidden-dir",
                crate::contract::EntryKind::Folder,
                "folder",
            );
            e.hidden = true;
            e
        },
        {
            let mut e = crate::contract::ListEntry::new(
                crate::contract::EntryId::new(4),
                ".cut-hidden.txt",
                crate::contract::EntryKind::File,
                "file",
            );
            e.hidden = true;
            e
        },
    ];
    let host = Host {
        src: ListSource::new(entries),
        coll: CollectionState::new(),
        look: Look::fallback(false),
        store,
        viewer,
        views: Rc::default(),
        built: Rc::default(),
        dim: true,
        cut: vec![4],
    };
    let mut rt = Runtime::new(host, view, (400.0, 400.0), Env::new(false, 1.0));
    rt.frame(0.0);
    for _ in 0..20 {
        rt.frame(DT);
    }

    let file_dim = strata_kit::slots::collection::file_icon_opacity(&rt.state.look);
    let hidden = strata_kit::slots::collection::hidden_opacity(&rt.state.look);
    let cut = strata_kit::slots::collection::cut_opacity(&rt.state.look);

    for (id, op) in by_key(&rt, GLYPH) {
        let want = match id {
            1 => file_dim,
            2 | 3 => hidden,
            4 => cut * hidden,
            other => panic!("unexpected row {other}"),
        };
        assert!(
            (op - want).abs() < 1e-4,
            "placeholder row {id}: got {op}, want {want}"
        );
    }

    rt.state.serve();
    rt.frame(DT);
    rt.frame(DT);

    for (id, op) in by_key(&rt, THUMB) {
        let want = match id {
            1 => 1.0,
            2 => hidden,
            other => panic!("unexpected thumb row {other}"),
        };
        assert!(
            (op - want).abs() < 1e-4,
            "thumbnail row {id}: got {op}, want {want}"
        );
    }

    // Disabling hidden dimming (collection.hidden.opacity = 1.0) must keep hidden file
    // placeholders at file_icon_opacity rather than brighter than regular files.
    rt.update(|s, _| {
        s.store.set_enabled(false);
        strata_kit::tokens::set(
            &mut s.look,
            "collection.hidden.opacity",
            strata_kit::tokens::Value::Number(1.0),
        )
        .unwrap();
    });
    for _ in 0..30 {
        rt.frame(DT);
    }
    for (id, op) in by_key(&rt, GLYPH) {
        let want = match id {
            1 | 2 => file_dim,
            3 => 1.0,
            4 => cut,
            other => panic!("unexpected row {other}"),
        };
        assert!(
            (op - want).abs() < 1e-3,
            "hidden_opacity=1.0 row {id}: got {op}, want {want}"
        );
    }
}

#[test]
fn corner_badge_chip_stays_vivid_outside_hidden_and_dimmed_opacity() {
    use crate::contract::{EntryId, EntryKind, ListEntry};
    use crate::thumbnails::{BADGE, CornerBadge, ResolvedChip, Step};
    use strata_kit::icons::IconName;

    let mut store = ThumbnailStore::default();
    let viewer = store.viewer();
    let entries = vec![
        // 1: visible + dimmed
        ListEntry::new(EntryId::new(1), "ignored.log", EntryKind::File, ""),
        // 2: hidden + dimmed + chip badge (e.g. modified dotfile)
        {
            let mut e = ListEntry::new(EntryId::new(2), ".env", EntryKind::File, "");
            e.hidden = true;
            e
        },
        // 3: hidden only + dot chip badge
        {
            let mut e = ListEntry::new(EntryId::new(3), ".gitignore", EntryKind::File, "");
            e.hidden = true;
            e
        },
    ];
    struct ChipHost {
        src: ListSource,
        coll: CollectionState,
        look: Look,
        store: ThumbnailStore,
        dimmed: Vec<u64>,
    }
    let host = ChipHost {
        src: ListSource::new(entries),
        coll: CollectionState::new(),
        look: Look::fallback(false),
        store,
        dimmed: vec![1, 2],
    };
    let mut rt = Runtime::new(
        host,
        |s: &ChipHost, _: &mut Cx<ChipHost>| {
            let slot = icon_slot(|s: &ChipHost| &s.store, Step::new(32), 18.0)
                .dim_files()
                .corner_badge(
                    |_: &ChipHost, _| 1,
                    |_: &ChipHost, rcx| match rcx.entry.id.get() {
                        2 => Some(CornerBadge::Chip(ResolvedChip {
                            fill: rcx.look.kit.c.warning.fg,
                            ink: rcx.look.ink_on(rcx.look.kit.c.warning.fg),
                            icon: Some(rcx.look.icon(IconName::Rename)),
                            dot: false,
                            cutout: None,
                        })),
                        3 => Some(CornerBadge::Chip(ResolvedChip {
                            fill: rcx.look.kit.c.danger.fg,
                            ink: rcx.look.ink_on(rcx.look.kit.c.danger.fg),
                            icon: Some(rcx.look.icon(IconName::Exclamation)),
                            dot: true,
                            cutout: None,
                        })),
                        _ => None,
                    },
                );
            Collection::new(
                "chips",
                |s: &ChipHost| (&s.src, &s.coll),
                |s: &mut ChipHost| (&s.src, &mut s.coll),
                |s: &ChipHost| &s.look,
                |_: &ChipHost| 1,
            )
            .icon(slot)
            .marks(|s: &ChipHost, id| RowMarks {
                dimmed: s.dimmed.contains(&id.get()),
                ..RowMarks::default()
            })
            .build(s)
        },
        (400.0, 300.0),
        Env::new(false, 1.0),
    );
    let _ = viewer;
    rt.frame(0.0);
    for _ in 0..10 {
        rt.frame(DT);
    }

    let op_of = |rt: &Runtime<ChipHost>, row_id: u64, key: &str| {
        let needle = format!("/row-{row_id}/");
        rt.elements()
            .into_iter()
            .find(|e| !e.exiting && e.path.contains(&needle) && e.key.as_deref() == Some(key))
            .unwrap_or_else(|| panic!("missing {key} in {needle}"))
            .opacity
    };

    let hidden = strata_kit::slots::collection::hidden_opacity(&rt.state.look);
    let dimmed = strata_kit::slots::collection::dimmed_opacity(&rt.state.look);
    let both = hidden.min(dimmed).max(0.45);

    assert!((op_of(&rt, 1, GLYPH) - dimmed).abs() < 1e-4);
    assert!((op_of(&rt, 2, GLYPH) - both).abs() < 1e-4);
    assert!((op_of(&rt, 3, GLYPH) - hidden).abs() < 1e-4);
    // Chips paint outside dim_hidden so both icon and dot chips stay at full opacity.
    assert!((op_of(&rt, 2, BADGE) - 1.0).abs() < 1e-4);
    assert!((op_of(&rt, 3, BADGE) - 1.0).abs() < 1e-4);

    // Live override of collection.dimmed.opacity invalidates row memos.
    rt.update(|s, _| {
        strata_kit::tokens::set(
            &mut s.look,
            "collection.dimmed.opacity",
            strata_kit::tokens::Value::Number(0.48),
        )
        .unwrap();
    });
    for _ in 0..20 {
        rt.frame(DT);
    }
    assert!((op_of(&rt, 1, GLYPH) - 0.48).abs() < 1e-3);
    assert!((op_of(&rt, 2, GLYPH) - 0.48).abs() < 1e-3);
    assert!((op_of(&rt, 2, BADGE) - 1.0).abs() < 1e-3);
}
