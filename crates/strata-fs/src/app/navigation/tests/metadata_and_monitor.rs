// SPDX-License-Identifier: MIT

use super::*;
use DirectoryChange::{Move, Remove, Upsert};
use MetadataValue::{Known, Unavailable, Unknown};

fn unk(path: &str) -> MetadataUpdate {
    MetadataUpdate {
        location: loc(path),
        size: Unknown,
        modified_unix_seconds: Unknown,
        created_unix_seconds: Unknown,
        mode: Unknown,
        image_dimensions: Unknown,
        child_count: Unknown,
        duration_seconds: Unknown,
        listable: Unknown,
    }
}
fn upd(path: &str, size: u64, mtime: i64) -> MetadataUpdate {
    MetadataUpdate {
        size: Known(size),
        modified_unix_seconds: Known(mtime),
        ..unk(path)
    }
}
fn files(ns: &[&str]) -> Vec<FileEntry> {
    ns.iter()
        .map(|n| file(&format!("/fixture/{n}"), n))
        .collect()
}
fn spans(s: &[EntrySplice]) -> Vec<(usize, usize)> {
    s.iter().map(|x| (x.position, x.removed)).collect()
}
fn ch(
    s: &mut NavigationState,
    r: &Location,
    c: DirectoryChange,
) -> (Vec<EntrySplice>, Option<usize>) {
    s.apply_directory_change(0, r, c).expect("ok")
}

#[test]
fn metadata_fill_resolution_gap_targets_and_counts() {
    let mut s = loaded("/fixture", files(&["bravo", "alpha"]));
    let order = col_names(&s, 0);
    let batch = vec![
        upd("/fixture/alpha", 10, 100),
        upd("/fixture/bravo", 20, 200),
    ];
    assert_eq!(s.apply_metadata(RequestId(1), batch), Some((0, vec![0, 1])));
    assert_eq!(col_names(&s, 0), order);
    assert_eq!(s.columns[0].entries[0].size, Known(10));
    assert!(
        s.apply_metadata(RequestId(2), vec![upd("/fixture/alpha", 99, 99)])
            .is_none()
    );
    assert!(
        s.apply_metadata(RequestId(1), vec![upd("/fixture/ghost", 99, 99)])
            .is_none()
    );

    // resolve_entry_at follows splices & never retargets removed entries.
    let (root, tgt) = (loc("/fixture"), loc("/fixture/bravo"));
    assert_eq!(s.resolve_entry_at(0, 0, &tgt).map(|(p, _)| p), Some(1));
    ch(&mut s, &root, Upsert(file("/fixture/aardvark", "aardvark")));
    assert_eq!(s.resolve_entry_at(0, 1, &tgt).map(|(p, _)| p), Some(2));
    ch(&mut s, &root, Remove(loc("/fixture/alpha")));
    let (pos, e) = s.resolve_entry_at(0, 2, &tgt).expect("ok");
    assert_eq!(pos, 1);
    assert_eq!(e.size, Known(20));
    ch(&mut s, &root, Remove(tgt.clone()));
    assert!(s.resolve_entry_at(0, 1, &tgt).is_none() && s.resolve_entry_at(1, 0, &tgt).is_none());

    // Positioned fill applies in place & flags moved rows.
    let mut ps = loaded("/fixture", files(&["alpha", "bravo", "charlie"]));
    let u1 = vec![
        (0, upd("/fixture/alpha", 30, 100)),
        (2, upd("/fixture/charlie", 10, 200)),
    ];
    let (_, p1, st1) = ps.apply_positioned_metadata(RequestId(1), u1).expect("ok");
    assert!(p1 == [0, 2] && st1.is_empty());
    ps.columns[0].entries.remove(0);
    let u2 = vec![
        (1, upd("/fixture/bravo", 20, 150)),
        (2, upd("/fixture/charlie", 10, 200)),
    ];
    let (_, p2, st2) = ps.apply_positioned_metadata(RequestId(1), u2).expect("ok");
    assert!(p2.is_empty() && st2.len() == 2);

    // Never clobbers known fields.
    let h = FileEntry {
        size: Known(50),
        ..file("/fixture/h", "h")
    };
    let mut nc = loaded("/fixture", vec![h]);
    let m = MetadataUpdate {
        modified_unix_seconds: Known(300),
        image_dimensions: Known((1920, 1080)),
        ..unk("/fixture/h")
    };
    assert!(nc.apply_metadata(RequestId(1), vec![m]).is_some());
    assert!(
        nc.apply_metadata(RequestId(1), vec![unk("/fixture/h")])
            .is_none()
    );
    let e = &nc.columns[0].entries[0];
    assert_eq!(e.size, Known(50));
    assert_eq!(e.modified_unix_seconds, Known(300));

    // Unknown sort metadata targets & entry counts.
    let done = FileEntry {
        size: Known(5),
        modified_unix_seconds: Known(60),
        ..file("/fixture/done", "done")
    };
    let nb = FileEntry {
        created_unix_seconds: Unavailable,
        ..file("/fixture/nb", "nb")
    };
    let gaps = loaded("/fixture", vec![named("/fixture/sub", "sub"), done, nb]);
    let mg: Vec<_> = gaps
        .column_unknown_sort_metadata(0, SortKey::Modified)
        .map(|(p, l)| (p, l.display_path()))
        .collect();
    let cg: Vec<_> = gaps
        .column_unknown_sort_metadata(0, SortKey::Created)
        .map(|(_, l)| l.display_path())
        .collect();
    assert_eq!(mg, [(0, "/fixture/sub".into()), (2, "/fixture/nb".into())]);
    assert_eq!(cg, ["/fixture/sub", "/fixture/done"]);

    let mut c = NavigationState::default();
    assert_eq!(c.column_entry_counts(0), None);
    let hid = FileEntry {
        is_hidden: true,
        ..file("/fixture/.h", ".h")
    };
    list(
        &mut c,
        "/fixture",
        vec![named("/fixture/d", "d"), file("/fixture/f", "f"), hid],
    );
    assert_eq!(
        c.column_entry_counts(0),
        Some(ColumnEntryCounts {
            total: 2,
            files: 1,
            folders: 1
        })
    );
    c.set_show_hidden(true);
    assert_eq!(
        c.column_entry_counts(0),
        Some(ColumnEntryCounts {
            total: 3,
            files: 2,
            folders: 1
        })
    );
}

#[test]
fn monitor_camera_order_splices_removals_moves_and_external_changes() {
    let mut cam = NavigationState::default();
    let cr = Location::uri("gphoto2://camera/");
    cam.navigate(cr.clone(), RequestId(1));
    let ph = |n: &str| FileEntry {
        location: Location::uri(format!("gphoto2://camera/202609_a/{n}")),
        kind: EntryKind::File,
        ..named("/u", n)
    };
    cam.apply_batch(RequestId(1), vec![ph("z.jpg"), ph("m.jpg")]);
    cam.set_selection(0, &[1], Some(1));
    assert_eq!(ch(&mut cam, &cr, Upsert(ph("a.jpg"))).0[0].position, 2);
    let u = FileEntry {
        display_name: "b.jpg".into(),
        size: Known(99),
        ..ph("m.jpg")
    };
    let (sp, _) = ch(&mut cam, &cr, Upsert(u));
    assert_eq!(spans(&sp), [(1, 1)]);
    assert_eq!(cam.selected_positions(0), [1]);
    assert_eq!(col_names(&cam, 0), ["z.jpg", "b.jpg", "a.jpg"]);
    ch(&mut cam, &cr, Remove(ph("z.jpg").location));
    assert_eq!(cam.selected_positions(0), [0]);
    assert_eq!(cam.columns[0].entries[0].size, Known(99));

    // Sorted insert, in-place splice, reposition, selection-preserving removal.
    let home = loc("/home");
    let mut s = loaded("/home", children("/home", &["alpha", "charlie"]));
    assert_eq!(
        spans(&ch(&mut s, &home, Upsert(named("/home/bravo", "bravo"))).0),
        [(1, 0)]
    );
    let mod_b = FileEntry {
        size: Known(99),
        ..named("/home/bravo", "bravo")
    };
    assert_eq!(spans(&ch(&mut s, &home, Upsert(mod_b)).0), [(1, 1)]);
    assert_eq!(
        ch(&mut s, &home, Upsert(named("/home/alpha", "zulu")))
            .0
            .len(),
        2
    );
    assert!(s.select(0, 1));
    let (_, sel) = ch(&mut s, &home, Remove(loc("/home/bravo")));
    assert_eq!(sel, Some(0));
    assert_eq!(s.columns[0].entries[0].display_name, "charlie");

    for pf in [false, true] {
        let mut r = NavigationState::default();
        r.set_preserve_fill_on_removal(pf);
        list(&mut r, "/home", children("/home", &ABC));
        assert!(r.select(0, 1));
        let (_, sel) = ch(&mut r, &home, Remove(loc("/home/bravo")));
        assert_eq!(sel, Some(1));
        assert_eq!(
            r.columns[0]
                .selected_locations
                .contains(&loc("/home/charlie")),
            !pf
        );
    }

    // Moves follow selection and preserve loaded details only for unchanged files.
    let png = |p: &str, n: &str| FileEntry {
        size: Known(100),
        modified_unix_seconds: Known(10),
        ..named(p, n)
    };
    for kind in ["name", "size", "ext", "fresh"] {
        let old = FileEntry {
            image_dimensions: Known((20, 30)),
            duration_seconds: Unavailable,
            ..png("/home/old.png", "old.png")
        };
        let mut mv = loaded("/home", vec![old]);
        assert!(mv.select(0, 0));
        let mut ren = png("/home/new.png", "new.png");
        match kind {
            "size" => ren.size = Known(200),
            "ext" => {
                ren.native_name = "new.mp4".into();
                ren.display_name = "new.mp4".into();
                ren.location = loc("/home/new.mp4");
            }
            "fresh" => ren.image_dimensions = Known((40, 50)),
            _ => {}
        }
        let (sp, sel) = ch(
            &mut mv,
            &home,
            Move {
                from: loc("/home/old.png"),
                entry: ren,
            },
        );
        let exp = match kind {
            "name" => Known((20, 30)),
            "fresh" => Known((40, 50)),
            _ => Unknown,
        };
        assert_eq!(sel, Some(0));
        assert_eq!(mv.columns[0].entries[0].image_dimensions, exp);
        assert_eq!(sp.last().expect("ok").entries[0].image_dimensions, exp);
    }

    // External move rebases open descendants; local & remote external removals close affected columns.
    let mut ext = NavigationState::default();
    ext.navigate(loc("/home"), RequestId(1));
    assert!(ext.descend(0, loc("/home/old"), RequestId(2)));
    assert!(ext.descend(1, loc("/home/old/deep"), RequestId(3)));
    let mv = Move {
        from: loc("/home/old"),
        entry: named("/home/new", "new"),
    };
    let after_mv = ext.path_after_external_change(0, &mv).expect("ok");
    assert_eq!(
        after_mv.locations(),
        ["/home", "/home/new", "/home/new/deep"].map(loc)
    );
    let after_rm = ext
        .path_after_external_change(0, &Remove(loc("/home/old")))
        .expect("ok");
    assert_eq!(after_rm.locations(), &[loc("/home")]);

    let (rr, rs) = (
        Location::uri("sftp://u@h/m/s"),
        Location::uri("sftp://u@h/m/s/rem"),
    );
    let mut rem = NavigationState::default();
    rem.navigate(rr.clone(), RequestId(1));
    assert!(rem.descend(0, rs.clone(), RequestId(2)));
    let after_rem = rem.path_after_external_change(0, &Remove(rs)).expect("ok");
    assert_eq!(after_rem.locations(), &[rr]);
}
