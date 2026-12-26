// SPDX-License-Identifier: MIT

use std::{path::Path, rc::Rc};

use rune::{Key, Mods};
use strata_components::{
    collection::{
        element::CollectionState,
        selection::{Extend, Position},
    },
    contract::EntrySource,
    thumbnails::{Outcome, State, Step, ThumbnailStore, Viewport},
};
use strata_core::model::{EntryKind, FileEntry, Location, MetadataValue as MV};
use strata_fs::{
    adapters::LocalFileSource,
    app::{Browser, BrowserEvent},
};

use super::{Moving, adopt, sync_rule};
use crate::{
    App,
    events::{self, Change, Marks},
    listing::{Column, Edit, Load, Row},
    slots::Ids,
    test_support::{
        PATIENCE, fixture,
        view::{Shape, browser_holds, hosted_in, idle, open, press, wait},
    },
};

const LIST: Shape = Shape {
    described: "List view",
    list: "list",
    entry: "list-item",
};

fn entry(path: &str, mtime: MV<i64>, size: MV<u64>) -> FileEntry {
    let p = Path::new(path);
    let name = p.file_name().unwrap().to_str().unwrap().to_owned();
    FileEntry {
        location: Location::local(p),
        thumbnail_path: None,
        native_name: name.clone().into(),
        display_name: name,
        kind: EntryKind::File,
        size,
        modified_unix_seconds: mtime,
        created_unix_seconds: MV::Unknown,
        recent_unix_seconds: MV::Unknown,
        recent_uri: None,
        mode: MV::Known(0o644),
        image_dimensions: MV::Unknown,
        child_count: MV::Unknown,
        duration_seconds: MV::Unknown,
        listable: MV::Unknown,
        is_hidden: false,
    }
}

fn plain(name: &str) -> FileEntry {
    entry(&format!("/tmp/root/{name}"), MV::Unknown, MV::Known(4))
}

fn col_of(ids: &Ids, names: &[&str]) -> Column {
    let mut col = Column::new(Location::local("/tmp/root"), false, None);
    col.apply(Edit::Replace(
        names.iter().map(|n| Row::of(plain(n), ids)).collect(),
    ));
    col.set_load(Load::Listed);
    col
}

#[test]
fn moving_selection_adopt_and_relocation_events() {
    let ids = Ids::default();
    let id = |n| ids.of(&Location::local(format!("/tmp/root/{n}")));
    let (id_a, id_old, id_c, id_new) = (id("a.txt"), id("old.txt"), id("c.txt"), id("new.txt"));
    let id_other = ids.of(&Location::local("/tmp/other/old.txt"));

    // Select-all handover & single consumption.
    let mut col = col_of(&ids, &["a.txt", "old.txt", "c.txt"]);
    let mut sel = CollectionState::new();
    sel.selection.select_all(&col);
    let mut moving = Moving::default();
    moving.moved(id_old, id_new, |i| col.position_of(i).is_some());
    col.apply(Edit::Replace(
        ["a.txt", "new.txt", "c.txt"]
            .map(|n| Row::of(plain(n), &ids))
            .into(),
    ));
    assert_eq!(moving.arrived(&col, &mut sel), [(id_old, id_new)]);
    sel.selection.sync(&col, sync_rule(&col));
    assert_eq!(sel.selection.selected_ids(&col), [id_a, id_new, id_c]);
    assert!(moving.arrived(&col, &mut sel).is_empty());

    // Target held in base & flipped off does not panic; adopt updates anchor; ItemRelocated same-parent only.
    let col = col_of(&ids, &["a.txt", "c.txt", "new.txt"]);
    let mut sel = CollectionState::new();
    sel.selection.select_only(&col, 0);
    sel.selection.toggle(&col, 2);
    sel.selection.extend_to(&col, 1, Extend::Add);
    sel.selection.toggle_in_run(&col, 2);
    assert!(!sel.selection.contains(&col, id_new) && sel.selection.holds(id_new));
    moving.moved(id_other, id_new, |i| i == id_other);
    assert_eq!(moving.arrived(&col, &mut sel), [(id_other, id_new)]);

    let _ = sel.selection.restore(&Position {
        cursor: Some(id_c),
        cursor_index: Some(1),
        anchor: Some(id_a),
        selected: vec![id_c],
        provisional: false,
        scroll: None,
    });
    adopt(
        &col,
        &mut sel,
        &Marks {
            cursor: Some(id_c),
            selected: vec![id_c],
            anchor: Some(id_c),
            provisional: false,
        },
    );
    assert_eq!(sel.selection.anchor(), Some(id_c));

    let browser = Browser::new(Rc::new(LocalFileSource));
    let reloc = |to| BrowserEvent::ItemRelocated {
        from: Location::local("/tmp/root/a.txt"),
        to: Location::local(to),
        merged: false,
    };
    assert!(
        events::read(&reloc("/tmp/root/b.txt"), &browser, &ids)
            .changes
            .iter()
            .any(|c| matches!(c, Change::Moved { .. }))
    );
    assert!(
        events::read(&reloc("/tmp/root/dest/a.txt"), &browser, &ids)
            .changes
            .is_empty()
    );
}

#[test]
fn move_out_and_undo_keep_keyboard_on_neighbour() {
    hosted_in(
        "handover::tests",
        "list",
        "move_out_and_undo_keep_keyboard_on_neighbour",
        test_move_out,
    );
}

fn test_move_out(mut host: crate::host::offscreen::Offscreen) {
    let plain = Mods::default();
    let folder = fixture();
    let root = folder.path().to_owned();
    open(&mut host, LIST, &root);
    press(&mut host, Key::End, plain);
    press(&mut host, Key::Up, plain);
    wait(&mut host, LIST, "readme.md", |s| {
        s.focused.as_deref() == Some("readme.md")
    });

    let (from, into) = (root.join("readme.md"), root.join("archive"));
    host.runtime().update(move |app: &mut App, _| {
        crate::transfer::start_drop_transfer(
            app,
            Location::local(&into),
            vec![Location::local(&from)],
            true,
        );
    });
    assert!(host.run_until(PATIENCE, |_| root.join("archive/readme.md").exists()));
    let seen = wait(&mut host, LIST, "todo.txt", |s| {
        s.focused.as_deref() == Some("todo.txt")
    });
    assert!(seen.selected.is_empty());
    idle(&mut host);
    assert_eq!(browser_holds(&host), (Vec::new(), None));

    press(
        &mut host,
        Key::Command('z'),
        Mods {
            ctrl: true,
            cmd: true,
            ..plain
        },
    );
    assert!(host.run_until(PATIENCE, |_| root.join("readme.md").exists()));
    wait(&mut host, LIST, "relisted", |s| {
        s.entries.iter().any(|[n, _]| n == "readme.md")
    });
    idle(&mut host);
    let at_rest = wait(&mut host, LIST, "rest", |_| true);
    assert!(at_rest.focused.as_deref() == Some("todo.txt") && at_rest.selected.is_empty());

    press(&mut host, Key::Up, plain);
    let seen = wait(&mut host, LIST, "readme.md", |s| {
        s.focused.as_deref() == Some("readme.md")
    });
    assert_eq!(seen.selected, ["readme.md"]);
    assert_eq!(
        browser_holds(&host),
        (vec!["readme.md".into()], Some("readme.md".into()))
    );
}

#[test]
fn moving_relocates_thumbnail_only_when_facts_match() {
    let ids = Ids::default();
    let initial = entry("/tmp/p/a.png", MV::Unknown, MV::Unknown);
    let from = ids.of(&initial.location);
    let mut col = Column::new(Location::local("/tmp/p"), false, None);
    col.apply(Edit::Replace(vec![Row::of(initial.clone(), &ids)]));
    let old_key = col.entry(0).thumbnail.unwrap();

    let mut store = ThumbnailStore::default();
    let viewer = store.viewer();
    let _ = store.sync(
        viewer,
        &col,
        Viewport::new(0..1, Step::new(128)).listing(col.thumb_version()),
    );
    let req = store.pop(0.0).unwrap();
    let _ = store.complete(
        req.ticket,
        Outcome::Ready {
            width: 4,
            height: 4,
            rgba: vec![255; 64],
        },
        0.1,
    );
    col.apply(Edit::Refill(vec![(
        0,
        Row::of(entry("/tmp/p/a.png", MV::Known(100), MV::Known(512)), &ids),
    )]));

    let renamed = entry("/tmp/p/b.png", MV::Known(100), MV::Known(512));
    let to = ids.of(&renamed.location);
    let mut moving = Moving::default();
    moving.moved_in(from, to, std::slice::from_ref(&col));
    col.apply(Edit::Splice(vec![(
        0,
        1,
        vec![Row::of(renamed.clone(), &ids)],
    )]));
    let new_key = col.entry(0).thumbnail.unwrap();
    assert_eq!(
        (moving.arriving(&col), moving.take_thumbnails()),
        (vec![(from, to)], vec![(old_key, new_key)])
    );
    assert!(store.relocate(old_key, new_key));
    let _ = store.resync(viewer, &col, col.thumb_version());
    assert!(store.pop(0.2).is_none() && matches!(store.state(new_key), State::Ready { .. }));

    for (a, b, bm, bsz) in [
        ("/tmp/p/a.png", "/tmp/p/a.jpg", 100, 512),
        ("/tmp/p/a.png", "/tmp/p/b.png", 200, 1024),
        ("/tmp/p/a.txt", "/tmp/p/b.txt", 100, 12),
    ] {
        let (e1, e2) = (
            entry(a, MV::Known(100), MV::Known(512)),
            entry(b, MV::Known(bm), MV::Known(bsz)),
        );
        let (f, t) = (ids.of(&e1.location), ids.of(&e2.location));
        let mut c = Column::new(Location::local("/tmp/p"), false, None);
        c.apply(Edit::Replace(vec![Row::of(e1.clone(), &ids)]));
        let mut m = Moving::default();
        m.moved_in(f, t, std::slice::from_ref(&c));
        c.apply(Edit::Splice(vec![(0, 1, vec![Row::of(e2.clone(), &ids)])]));
        assert!(m.arriving(&c) == [(f, t)] && m.take_thumbnails().is_empty());
    }
}
