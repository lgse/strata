// SPDX-License-Identifier: MIT

use std::cell::Cell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;

use rune::{Cx, El, Env, Mods, Runtime, Tx, WheelEvent, col, row};
use strata_kit::look::Look;

use crate::collection::element::{Collection, CollectionState};
use crate::collection::selection::{Listing, ScrollMemo};
use crate::contract::{
    EntryId, EntryKind, EntrySource, LinkTarget, ListEntry, ListSource, ThumbKey,
};
use crate::icons_grid::{IconsGrid, IconsGridState, IconsParts, SizeCommand, SizeRequest};
use crate::thumbnails::{Outcome, ThumbnailStore, ViewerId};

const DT: f64 = 1.0 / 60.0;
const SCOPE: &str = "grid";

struct Host {
    src: ListSource,
    coll: CollectionState,
    grid: IconsGridState,
    look: Look,
    store: ThumbnailStore,
    viewer: ViewerId,
    thumb_version: u64,
    size: f32,
    details: HashMap<EntryId, Arc<str>>,
    detail_reads: Rc<Cell<usize>>,
    views: Rc<Cell<usize>>,
    wheels: usize,
    takes_wheels: bool,
    wheel_zoom: bool,
    w: f32,
    h: f32,
    second: Option<(CollectionState, IconsGridState)>,
}

fn source(n: usize) -> ListSource {
    let entries = (0..n)
        .map(|i| {
            let mut e = ListEntry::new(
                EntryId::new(i as u64 + 1),
                format!("img-{i}.jpg"),
                EntryKind::File,
                "file_image",
            );
            e.thumbnail = Some(ThumbKey::new(10_000 + i as u64));
            e
        })
        .collect();
    ListSource::new(entries)
}

fn host(n: usize, w: f32, h: f32) -> Host {
    let mut store = ThumbnailStore::default();
    let viewer = store.viewer();
    Host {
        src: source(n),
        coll: CollectionState::new(),
        grid: IconsGridState::new(),
        look: Look::fallback(false),
        store,
        viewer,
        thumb_version: 1,
        size: 64.0,
        details: HashMap::new(),
        detail_reads: Rc::default(),
        views: Rc::default(),
        wheels: 0,
        takes_wheels: false,
        wheel_zoom: true,
        w,
        h,
        second: None,
    }
}

fn grid(s: &Host) -> IconsGrid<Host> {
    let reads = s.detail_reads.clone();
    IconsGrid::new(
        SCOPE,
        |_: &Host| {
            Collection::new(
                SCOPE,
                |s: &Host| (&s.src, &s.coll),
                |s: &mut Host| (&s.src, &mut s.coll),
                |s: &Host| &s.look,
                |_: &Host| 1,
            )
        },
        |s: &Host| IconsParts {
            source: &s.src,
            collection: &s.coll,
            grid: &s.grid,
            size: s.size,
            listing: s.thumb_version,
            look: &s.look,
            thumbs: Some((&s.store, s.viewer)),
        },
        |s: &mut Host| &mut s.grid,
    )
    .thumbs_mut(|s: &mut Host| Some((&mut s.store, s.viewer, &s.src as &dyn EntrySource)))
    .details(
        |s: &Host, rcx| {
            s.details
                .get(&rcx.entry.id)
                .map_or(0, |d| d.len() as u64 + 1)
        },
        move |s: &Host, rcx| {
            reads.set(reads.get() + 1);
            s.details.get(&rcx.entry.id).cloned()
        },
    )
    .on_size(|s: &mut Host, r, _| {
        if let SizeRequest::Step { to, .. } = r {
            s.size = to;
        }
    })
    .on_wheel(|s: &mut Host, _, _| {
        s.wheels += 1;
        s.takes_wheels
    })
    .wheel_zoom(s.wheel_zoom)
}

fn view(s: &Host, cx: &mut Cx<Host>) -> El {
    s.views.set(s.views.get() + 1);
    let w = s.w / if s.second.is_some() { 2.0 } else { 1.0 };
    let mut r = row().size(s.w, s.h).child(
        col()
            .w(w)
            .h_full()
            .child(grid(s).scale(cx.env().scale).build(s)),
    );
    if s.second.is_some() {
        let g2 = IconsGrid::new(
            "second",
            |_: &Host| {
                Collection::new(
                    "second",
                    |s: &Host| (&s.src, &s.second.as_ref().unwrap().0),
                    |s: &mut Host| (&s.src, &mut s.second.as_mut().unwrap().0),
                    |s: &Host| &s.look,
                    |_: &Host| 1,
                )
            },
            |s: &Host| {
                let (coll, grid) = s.second.as_ref().unwrap();
                IconsParts {
                    source: &s.src,
                    collection: coll,
                    grid,
                    size: s.size,
                    listing: 1,
                    look: &s.look,
                    thumbs: None,
                }
            },
            |s: &mut Host| &mut s.second.as_mut().unwrap().1,
        );
        r = r.child(col().w(w).h_full().child(g2.build(s)));
    }
    r
}

fn runtime(h: Host, scale: f32) -> Runtime<Host> {
    let (w, hh) = (h.w, h.h);
    let mut rt = Runtime::new(h, view, (w, hh), Env::new(false, scale));
    for _ in 0..4 {
        rt.frame(DT);
    }
    rt
}

fn serve(s: &mut Host) -> usize {
    let mut n = 0;
    while let Some(r) = s.store.pop(0.0) {
        let px = r.step.px();
        let ready = Outcome::Ready {
            width: px,
            height: px,
            rgba: vec![200; (px * px * 4) as usize],
        };
        s.store.complete(r.ticket, ready, 0.0);
        n += 1;
    }
    n
}

#[test]
fn incremental_rebuilds_poll_shared_size_and_scroll_restore() {
    // Keep the scrollable fixture inside Rune’s initial overscan, so newly mounted
    // tiles do not count as rebuilds when the details change.
    let mut rt = runtime(host(60, 900.0, 600.0), 1.0);
    let shown = rt.state.coll.visible_range();
    assert!(shown.len() > 8);

    // Details update rebuilds only 1 tile; thumb completion & scroll run 0 views.
    rt.state.detail_reads.set(0);
    let views = rt.state.views.get();
    rt.update(|s, _| {
        s.details
            .insert(s.src.id_at(shown.start + 3), "1.2 MB".into());
    });
    rt.frame(DT);
    assert!(rt.state.views.get() == views + 1 && rt.state.detail_reads.get() == 1);

    rt.state.detail_reads.set(0);
    let views = rt.state.views.get();
    assert!(serve(&mut rt.state) > 0);
    for _ in 0..8 {
        rt.frame(DT);
    }
    assert!(rt.state.views.get() == views && rt.state.detail_reads.get() == 0);
    for _ in 0..5 {
        rt.wheel(450.0, 300.0, -48.0);
        serve(&mut rt.state);
        rt.frame(DT);
    }
    assert_eq!(rt.state.views.get(), views);

    // Poll detects host size change once & skips thumb-less flush.
    let mut rt = runtime(host(1, 900.0, 600.0), 1.0);
    rt.poll = Some(|s, _, tx| grid(s).poll(s, tx));
    let views = rt.state.views.get();
    rt.frame(DT);
    assert_eq!(rt.state.views.get(), views);
    rt.state.size = 96.0;
    rt.frame(DT);
    rt.frame(DT);
    assert_eq!(rt.state.views.get(), views + 1);

    let mut fh = host(0, 900.0, 600.0);
    fh.src = ListSource::new(
        (1..=10)
            .map(|i| ListEntry::new(EntryId::new(i), format!("dir-{i}"), EntryKind::Folder, ""))
            .collect(),
    );
    fh.grid.size.set(Some(64.0));
    fh.grid.pending_thumbs = Some(0..10);
    assert!(!grid(&fh).poll(&mut fh, &mut Tx::default()) && fh.grid.pending_thumbs.is_none());

    // Two grids share one size; scroll restores only when layout key matches width.
    let mut h = host(200, 1200.0, 600.0);
    h.second = Some((CollectionState::new(), IconsGridState::new()));
    let mut rt = runtime(h, 1.0);
    let before = rt.state.coll.per_line();
    rt.update(|s, tx| grid(s).apply_size(s, SizeCommand::Step(6), tx));
    for _ in 0..4 {
        rt.frame(DT);
    }
    let after = rt.state.coll.per_line();
    assert!(after < before && after == rt.state.second.as_ref().unwrap().0.per_line());

    let mut rt = runtime(host(2_000, 900.0, 600.0), 1.0);
    let lkey = |s: &Host| IconsGrid::<Host>::layout_key(s.coll.viewport().w, s.size, &s.look);
    let layout = lkey(&rt.state);
    rt.update(|s, _| {
        s.coll.set_layout_key(layout);
        s.coll.selection.select_only(&s.src, 2);
    });
    let back = rt
        .state
        .coll
        .selection
        .position(&rt.state.src)
        .with_scroll(ScrollMemo::new(layout, 5_000.0));
    rt.update(|s, tx| {
        s.coll
            .enter(SCOPE, &s.src, Some(&back), Listing::Complete, tx);
    });
    for _ in 0..10 {
        rt.frame(DT);
    }
    assert_eq!(rt.state.coll.scroll_offset(), 5_000.0);

    rt.update(|s, _| s.w = 400.0);
    for _ in 0..10 {
        rt.frame(DT);
    }
    let other = lkey(&rt.state);
    assert_ne!(other, layout);
    rt.update(|s, tx| {
        s.coll.set_layout_key(other);
        s.coll
            .enter(SCOPE, &s.src, Some(&back), Listing::Complete, tx);
    });
    for _ in 0..10 {
        rt.frame(DT);
    }
    assert!(rt.state.coll.visible_range().contains(&2));
}

#[test]
fn thumbnail_queue_resync_trough_jump_and_wheel_priority() {
    // 4K scale=2 queue settles within budget; prefetch covers whole lines.
    let mut h = host(20_000, 1920.0, 1080.0);
    h.size = 72.0;
    let mut rt = runtime(h, 2.0);
    let served: Vec<_> = (0..25)
        .map(|_| {
            let n = serve(&mut rt.state);
            rt.frame(DT);
            n
        })
        .collect();
    assert!(served[0] > 0 && served[10..].iter().all(|&n| n == 0));
    let st = rt.state.store.stats();
    assert!(st.bytes <= st.budget);

    let mut rt = runtime(host(2_000, 900.0, 600.0), 1.0);
    for _ in 0..10 {
        serve(&mut rt.state);
        rt.frame(DT);
    }
    let s = &rt.state;
    let per = s.coll.per_line();
    let loaded: Vec<_> = (0..s.src.len())
        .filter(|&i| {
            matches!(
                s.store.state(s.src.entry(i).thumbnail.unwrap()),
                crate::thumbnails::State::Ready { .. }
            )
        })
        .collect();
    let end = loaded.last().copied().unwrap() + 1;
    assert!(
        per > 1 && loaded.len() == end && end >= s.coll.visible_range().end + per && end % per == 0
    );

    // Listing version resyncs replaced thumbnail key; trough jump rebinds skipped thumbnails.
    let mut h = host(1_000, 900.0, 600.0);
    h.grid.set_bar_mode(crate::scroll::BarMode::Always);
    let mut rt = runtime(h, 1.0);
    rt.poll = Some(|s, _, tx| grid(s).poll(s, tx));
    serve(&mut rt.state);
    rt.frame(DT);
    let new_key = ThumbKey::new(999_999);
    rt.update(|s, _| {
        let mut entries = s.src.entries().to_vec();
        entries[0].thumbnail = Some(new_key);
        s.src = ListSource::new(entries);
        s.thumb_version += 1;
    });
    rt.frame(DT);
    assert!(
        serve(&mut rt.state) >= 1
            && matches!(
                rt.state.store.state(new_key),
                crate::thumbnails::State::Ready { .. }
            )
    );

    let trough = rt
        .elements()
        .into_iter()
        .find(|e| !e.exiting && e.key.as_deref() == Some("trough"))
        .unwrap()
        .rect;
    let (cx, cy) = (trough[0] + trough[2] / 2.0, trough[1] + trough[3] * 0.85);
    rt.pointer_move(cx, cy);
    rt.pointer_down(cx, cy);
    rt.pointer_up(cx, cy);
    for _ in 0..4 {
        rt.frame(DT);
        serve(&mut rt.state);
    }
    let shown = rt.state.coll.visible_range();
    assert!(shown.start > 50);
    let key = rt.state.src.entry(shown.start).thumbnail.unwrap();
    assert!(matches!(
        rt.state.store.state(key),
        crate::thumbnails::State::Ready { .. }
    ));

    // Wheel hook priority: plain scroll, Ctrl+Shift zoom, zoom off scrolls, host takes blocks both.
    let resize = Mods {
        ctrl: true,
        shift: true,
        ..Mods::default()
    };
    for (case, mods, takes, zoom, scrolls, resizes) in [
        ("plain", Mods::default(), false, true, true, false),
        ("ctrl+shift", resize, false, true, false, true),
        ("zoom off", resize, false, false, true, false),
        ("host takes", resize, true, true, false, false),
    ] {
        let mut h = host(400, 900.0, 600.0);
        (h.takes_wheels, h.wheel_zoom) = (takes, zoom);
        let mut rt = runtime(h, 1.0);
        let v = rt.state.coll.viewport();
        let (x, y) = (v.x + v.w / 2.0, v.y + v.h / 2.0);
        rt.pointer_move(x, y);
        rt.frame(DT);
        rt.wheel_event(WheelEvent::new(0.0, -120.0).at(x, y).mods(mods));
        for _ in 0..10 {
            rt.frame(DT);
        }
        assert_eq!(rt.state.wheels, 1, "{case}");
        assert_eq!(rt.state.coll.scroll_offset() > 0.0, scrolls, "{case}");
        assert_eq!(rt.state.size != 64.0, resizes, "{case}");
    }
}

#[test]
fn icons_grid_and_large_entry_glyph_apply_optical_stroke_scale() {
    use rune::row;
    use strata_kit::icons::{IconName, IconStrokeContext, catppuccin, stroke_scale};

    struct StrokeHost {
        src: ListSource,
        coll: CollectionState,
        grid: IconsGridState,
        look: Look,
        size: f32,
    }
    for size in [64.0_f32, 128.0] {
        let mut look = Look::fallback(false);
        look.icons = catppuccin::MOCHA;
        let host = StrokeHost {
            src: ListSource::new(vec![
                ListEntry::new(EntryId::new(1), "Docs", EntryKind::Folder, "strata-folder"),
                ListEntry::new(
                    EntryId::new(2),
                    "main.rs",
                    EntryKind::File,
                    "strata-ctp-rust",
                ),
            ]),
            coll: CollectionState::new(),
            grid: IconsGridState::new(),
            look,
            size,
        };
        let mut rt = Runtime::new(
            host,
            |s: &StrokeHost, _: &mut Cx<StrokeHost>| {
                let g = IconsGrid::new(
                    "grid",
                    |_: &StrokeHost| {
                        Collection::new(
                            "grid",
                            |s: &StrokeHost| (&s.src, &s.coll),
                            |s: &mut StrokeHost| (&s.src, &mut s.coll),
                            |s: &StrokeHost| &s.look,
                            |_: &StrokeHost| 1,
                        )
                    },
                    |s: &StrokeHost| IconsParts {
                        source: &s.src,
                        collection: &s.coll,
                        grid: &s.grid,
                        size: s.size,
                        listing: 1,
                        look: &s.look,
                        thumbs: None,
                    },
                    |s: &mut StrokeHost| &mut s.grid,
                );
                let folder = s.look.icon(IconName::Folder);
                let rust = s.look.icon_named("strata-ctp-rust").unwrap();
                let ink = s.look.kit.c.icon_accent;
                let folder_entry = s.src.entry(0);
                let ref_bar = row()
                    .child(rune::icon(folder, s.size).color(ink).key("ref-folder-1x"))
                    .child(
                        rune::icon(folder, s.size)
                            .color(ink)
                            .icon_stroke_scale(stroke_scale(
                                folder,
                                s.size,
                                IconStrokeContext::Grid,
                            ))
                            .key("ref-folder-grid"),
                    )
                    .child(rune::icon(rust, s.size).color(ink).key("ref-rust-1x"))
                    .child(
                        rune::icon(rust, s.size)
                            .color(ink)
                            .icon_stroke_scale(stroke_scale(rust, s.size, IconStrokeContext::Grid))
                            .key("ref-rust-grid"),
                    )
                    .child(
                        crate::thumbnails::entry_glyph(&s.look, folder_entry, s.size, ink)
                            .key("ref-iface-glyph"),
                    );
                col()
                    .size(800.0, 600.0)
                    .child(ref_bar)
                    .child(col().w(800.0).h(400.0).child(g.build(s)))
            },
            (800.0, 600.0),
            Env::new(false, 1.0),
        );
        rt.frame(0.0);
        rt.frame(DT);

        let icon_uv = |rt: &Runtime<StrokeHost>, pred: &dyn Fn(&rune::ElementInfo) -> bool| {
            let r = rt.elements().into_iter().find(pred).expect("element").rect;
            let inst = rt
                .instances
                .iter()
                .find(|i| {
                    i.params[1] > 0.5
                        && (i.rect[0] - r[0]).abs() < 2.0
                        && (i.rect[1] - r[1]).abs() < 2.0
                        && (i.rect[2] - r[2]).abs() < 2.5
                        && (i.rect[3] - r[3]).abs() < 2.5
                })
                .expect("drawn icon instance");
            (inst.params[0], inst.uv)
        };

        let tile_folder = icon_uv(&rt, &|e| e.path.ends_with("row-1/icon/glyph"));
        let ref_folder_1x = icon_uv(&rt, &|e| e.key.as_deref() == Some("ref-folder-1x"));
        let ref_folder_grid = icon_uv(&rt, &|e| e.key.as_deref() == Some("ref-folder-grid"));
        assert_ne!(
            tile_folder, ref_folder_1x,
            "size={size}: grid folder must thin strokes"
        );
        assert_eq!(
            tile_folder, ref_folder_grid,
            "size={size}: grid folder must reuse Grid scale tile"
        );

        let tile_rust = icon_uv(&rt, &|e| e.path.ends_with("row-2/icon/glyph"));
        let ref_rust_1x = icon_uv(&rt, &|e| e.key.as_deref() == Some("ref-rust-1x"));
        let ref_rust_grid = icon_uv(&rt, &|e| e.key.as_deref() == Some("ref-rust-grid"));
        assert_ne!(
            tile_rust, ref_rust_1x,
            "size={size}: grid Catppuccin icon must scale strokes"
        );
        assert_eq!(
            tile_rust, ref_rust_grid,
            "size={size}: grid Catppuccin must reuse Grid scale tile"
        );

        let iface_folder = icon_uv(&rt, &|e| e.key.as_deref() == Some("ref-iface-glyph"));
        if size > 64.0 {
            assert_ne!(
                iface_folder, ref_folder_1x,
                "size={size}: large Interface glyph must thin strokes"
            );
        } else {
            assert_eq!(
                iface_folder, ref_folder_1x,
                "size={size}: <=64 Interface glyph stays 1.0x"
            );
        }
    }
}

#[test]
fn symbolic_link_tiles_wear_the_link_emblem() {
    let mut h = host(0, 600.0, 400.0);
    let mut link = ListEntry::new(
        EntryId::new(1),
        "photos",
        EntryKind::Symlink(LinkTarget::Folder),
        "folder",
    );
    link.thumbnail = Some(ThumbKey::new(301));
    let plain = ListEntry::new(EntryId::new(2), "notes.txt", EntryKind::File, "file");
    h.src = ListSource::new(vec![link, plain]);
    let mut rt = runtime(h, 1.0);
    serve(&mut rt.state);
    rt.frame(DT);

    let rows = |key: &str| {
        rt.elements()
            .into_iter()
            .filter(|e| !e.exiting && e.key.as_deref() == Some(key))
            .filter_map(|e| {
                e.path
                    .split('/')
                    .find_map(|p| p.strip_prefix("row-"))?
                    .parse::<u64>()
                    .ok()
            })
            .collect::<Vec<_>>()
    };
    assert_eq!(rows(crate::thumbnails::SYMLINK), vec![1]);
    assert!(rows(crate::thumbnails::THUMB).contains(&1));
    assert!(rows(crate::thumbnails::GLYPH).contains(&2));
}

#[test]
fn hidden_tiles_dim_content_while_keeping_selection_frame_opaque() {
    let mut h = host(0, 600.0, 400.0);
    let mut visible_file =
        ListEntry::new(EntryId::new(1), "photo.png", EntryKind::File, "file_image");
    visible_file.thumbnail = Some(ThumbKey::new(201));
    let mut hidden_file = ListEntry::new(
        EntryId::new(2),
        ".secret.png",
        EntryKind::File,
        "file_image",
    );
    hidden_file.thumbnail = Some(ThumbKey::new(202));
    hidden_file.hidden = true;
    let mut hidden_dir = ListEntry::new(EntryId::new(3), ".config", EntryKind::Folder, "folder");
    hidden_dir.hidden = true;
    h.src = ListSource::new(vec![visible_file, hidden_file, hidden_dir]);
    h.details.insert(EntryId::new(1), Arc::from("12 KB"));
    h.details.insert(EntryId::new(2), Arc::from("4 KB"));
    h.details.insert(EntryId::new(3), Arc::from("2 items"));
    h.coll.selection.select_only(&h.src, 1);

    let mut rt = Runtime::new(
        h,
        |s: &Host, _: &mut Cx<Host>| col().w(s.w).h(s.h).child(grid(s).build(s)),
        (600.0, 400.0),
        Env::new(false, 1.0),
    );
    rt.frame(0.0);
    for _ in 0..10 {
        rt.frame(DT);
    }

    let hidden = strata_kit::slots::collection::hidden_opacity(&rt.state.look);
    let file_dim = strata_kit::slots::collection::file_icon_opacity(&rt.state.look);
    let opacity_of = |rt: &Runtime<Host>, row_id: u64, key: &str| {
        let needle = format!("/row-{row_id}/");
        rt.elements()
            .into_iter()
            .find(|e| !e.exiting && e.path.contains(&needle) && e.key.as_deref() == Some(key))
            .unwrap_or_else(|| panic!("missing {key} in {needle}"))
            .opacity
    };

    // Before thumbnails land: hidden file & folder placeholders dim to hidden_opacity without
    // double-dimming; frames stay 1.0 so selection highlight stays full strength.
    assert!((opacity_of(&rt, 1, crate::thumbnails::GLYPH) - file_dim).abs() < 1e-4);
    assert!((opacity_of(&rt, 2, crate::thumbnails::GLYPH) - hidden).abs() < 1e-4);
    assert!((opacity_of(&rt, 3, crate::thumbnails::GLYPH) - hidden).abs() < 1e-4);
    for id in [1, 2, 3] {
        assert!(
            (opacity_of(&rt, id, crate::collection::element::ICON) - 1.0).abs() < 1e-4,
            "tile frame for row {id} should stay opaque"
        );
    }
    assert!((opacity_of(&rt, 1, crate::collection::element::LABEL) - 1.0).abs() < 1e-4);
    assert!((opacity_of(&rt, 2, crate::collection::element::LABEL) - hidden).abs() < 1e-4);
    assert!((opacity_of(&rt, 3, crate::collection::element::LABEL) - hidden).abs() < 1e-4);
    assert!((opacity_of(&rt, 1, crate::icons_grid::DETAILS) - 1.0).abs() < 1e-4);
    assert!((opacity_of(&rt, 2, crate::icons_grid::DETAILS) - hidden).abs() < 1e-4);
    assert!((opacity_of(&rt, 3, crate::icons_grid::DETAILS) - hidden).abs() < 1e-4);

    // After thumbnails land: visible thumbnail draws at 1.0, hidden thumbnail draws at hidden_opacity.
    while let Some(req) = rt.state.store.pop(0.0) {
        let ready = Outcome::Ready {
            width: 2,
            height: 2,
            rgba: vec![255; 16],
        };
        rt.state.store.complete(req.ticket, ready, 0.0);
    }
    rt.frame(DT);
    rt.frame(DT);
    assert!((opacity_of(&rt, 1, crate::thumbnails::THUMB) - 1.0).abs() < 1e-4);
    assert!((opacity_of(&rt, 2, crate::thumbnails::THUMB) - hidden).abs() < 1e-4);

    // Setting collection.hidden.opacity = 1.0 keeps hidden file placeholders at file_icon_opacity.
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
    assert!((opacity_of(&rt, 1, crate::thumbnails::GLYPH) - file_dim).abs() < 1e-3);
    assert!((opacity_of(&rt, 2, crate::thumbnails::GLYPH) - file_dim).abs() < 1e-3);
    assert!((opacity_of(&rt, 3, crate::thumbnails::GLYPH) - 1.0).abs() < 1e-3);
}

#[test]
fn icons_grid_corner_badge_chip_stays_vivid_while_hidden_and_dimmed_tiles_dim_non_multiplicatively()
{
    use crate::collection::element::RowMarks;
    use crate::thumbnails::{BADGE, CornerBadge, ResolvedChip};
    use strata_kit::icons::IconName;

    struct ChipHost {
        src: ListSource,
        coll: CollectionState,
        grid: IconsGridState,
        look: Look,
        size: f32,
    }
    let host = ChipHost {
        src: ListSource::new(vec![
            ListEntry::new(EntryId::new(1), "ignored.tmp", EntryKind::File, ""),
            {
                let mut e = ListEntry::new(EntryId::new(2), ".env", EntryKind::File, "");
                e.hidden = true;
                e
            },
        ]),
        coll: CollectionState::new(),
        grid: IconsGridState::new(),
        look: Look::fallback(false),
        size: 96.0,
    };
    let mut rt = Runtime::new(
        host,
        |s: &ChipHost, _: &mut Cx<ChipHost>| {
            IconsGrid::new(
                "grid",
                |_s: &ChipHost| {
                    Collection::new(
                        "grid",
                        |s: &ChipHost| (&s.src, &s.coll),
                        |s: &mut ChipHost| (&s.src, &mut s.coll),
                        |s: &ChipHost| &s.look,
                        |_: &ChipHost| 1,
                    )
                    .marks(|_: &ChipHost, id| RowMarks {
                        dimmed: id.get() == 1 || id.get() == 2,
                        ..RowMarks::default()
                    })
                },
                |s: &ChipHost| IconsParts {
                    source: &s.src,
                    collection: &s.coll,
                    grid: &s.grid,
                    size: s.size,
                    listing: 1,
                    look: &s.look,
                    thumbs: None,
                },
                |s: &mut ChipHost| &mut s.grid,
            )
            .corner_badge(
                |_: &ChipHost, _| 1,
                |_: &ChipHost, rcx| {
                    (rcx.entry.id.get() == 2).then(|| {
                        CornerBadge::Chip(ResolvedChip {
                            fill: rcx.look.kit.c.warning.fg,
                            ink: rcx.look.ink_on(rcx.look.kit.c.warning.fg),
                            icon: Some(rcx.look.icon(IconName::Rename)),
                            dot: false,
                            cutout: None,
                        })
                    })
                },
            )
            .build(s)
        },
        (500.0, 400.0),
        Env::new(false, 1.0),
    );
    rt.frame(0.0);
    for _ in 0..10 {
        rt.frame(DT);
    }

    let opacity_of = |rt: &Runtime<ChipHost>, row_id: u64, key: &str| {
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

    assert!((opacity_of(&rt, 1, crate::thumbnails::GLYPH) - dimmed).abs() < 1e-4);
    assert!((opacity_of(&rt, 2, crate::thumbnails::GLYPH) - both).abs() < 1e-4);
    assert!((opacity_of(&rt, 2, crate::collection::element::LABEL) - both).abs() < 1e-4);
    assert!((opacity_of(&rt, 2, BADGE) - 1.0).abs() < 1e-4);
}
