// SPDX-License-Identifier: MIT

use std::{
    ffi::OsStr,
    os::unix::ffi::OsStrExt,
    path::{Path, PathBuf},
};

use super::*;
use crate::{
    adapters::{MountTable, RemovableRoot, mount_watch},
    model::Location,
    test_support::in_own_process,
};

fn local(path: &str) -> FolderKey {
    FolderKey::local(Path::new(path)).expect("ok")
}
fn volume(uuid: &str, rel: &str) -> FolderKey {
    FolderKey::on_volume(uuid, Path::new(rel)).expect("ok")
}
fn sorted(key: SortKey, dir: SortDirection) -> FolderView {
    FolderView {
        sort: Some((key, dir, crate::model::NameComparison::default())),
        ..FolderView::default()
    }
}
fn sized(px: i32) -> FolderView {
    FolderView {
        icons_size: Some(px),
        ..FolderView::default()
    }
}
fn set(views: &mut FolderViews, key: &FolderKey, view: FolderView) {
    views.update(key, |c| *c = view);
}
fn parse_clean(rows: &[(&str, u16, u64)]) -> FolderViews {
    let s: String = rows
        .iter()
        .map(|(p, sz, u)| format!("[[folder]]\npath = \"{p}\"\nicons_size = {sz}\nused = {u}\n"))
        .collect();
    FolderViews::parse(&s).expect("ok").0
}

#[test]
fn parse_round_trip_repair_prune_lru_and_merge() {
    let mut views = FolderViews::default();
    let (dl, ph, root) = (
        local("/home/me/Downloads"),
        volume("1234-ABCD", "DCIM/100"),
        volume("1234-ABCD", ""),
    );
    set(
        &mut views,
        &dl,
        sorted(SortKey::Modified, SortDirection::Descending),
    );
    set(
        &mut views,
        &ph,
        FolderView {
            sort: Some((
                SortKey::Size,
                SortDirection::Ascending,
                crate::model::NameComparison {
                    natural: false,
                    case_sensitive: true,
                },
            )),
            view_mode: Some("icons"),
            icons_size: Some(208),
            list_size: Some(40),
        },
    );
    set(&mut views, &root, sized(64));
    let (loaded, repaired) = FolderViews::parse(&views.to_toml().expect("ok")).expect("ok");
    assert!(
        !repaired
            && loaded.len() == 3
            && [&dl, &ph, &root]
                .iter()
                .all(|k| loaded.view(k) == views.view(k))
    );

    let (rv, repaired) = FolderViews::parse(
        "version = 1\n\
         [[folder]]\npath = \"/kept\"\nsort = \"size\"\ndirection = \"descending\"\nused = 3\n\
         [[folder]]\npath = \"relative\"\nicons_size = 64\n\
         [[folder]]\npath = \"/escapes/../p\"\nicons_size = 64\n\
         [[folder]]\nvolume = \"1234-ABCD\"\npath = \"/abs\"\nicons_size = 64\n\
         [[folder]]\npath = \"/bad-sort\"\nsort = \"recency\"\ndirection = \"descending\"\nicons_size = 128\n\
         [[folder]]\npath = \"/bad-view\"\nview_mode = \"tree\"\nicons_size = 128\n\
         [[folder]]\npath = \"/clamped\"\nicons_size = 9000\n\
         [[folder]]\npath = \"/kept\"\nsort = \"name\"\ndirection = \"ascending\"\nused = 1\n",
    )
    .expect("ok");
    assert!(
        repaired
            && rv.len() == 4
            && rv.view(&local("/kept")) == sorted(SortKey::Size, SortDirection::Descending)
            && rv.view(&local("/bad-sort")) == sized(128)
            && rv.view(&local("/bad-view")) == sized(128)
            && rv.view(&local("/clamped")).icons_size == Some(MAX_ICONS_THUMBNAIL_SIZE)
    );
    for bad in [
        "version = 1\n[[folder]\n",
        "version = 2\n",
        "version = \"1\"",
        "version = 0",
    ] {
        assert_eq!(
            FolderViews::parse(bad).expect_err("err").kind(),
            io::ErrorKind::InvalidData
        );
    }
    assert!(FolderViews::parse("folder = \"bad\"").expect("ok").1);

    let (mut busy, repaired) = FolderViews::parse(&format!(
        "[[folder]]\npath = \"/busy\"\nicons_size = 64\nused = {}\n",
        i64::MAX
    ))
    .expect("ok");
    assert!(!repaired && busy.touch(&local("/busy")));
    set(
        &mut busy,
        &local("/new"),
        sorted(SortKey::Size, SortDirection::Ascending),
    );
    assert_eq!(
        FolderViews::parse(&busy.to_toml().expect("ok"))
            .expect("ok")
            .0
            .len(),
        2
    );

    // Update, default pruning, and LRU eviction across updates, restore, and parse.
    let mut views = FolderViews::default();
    let view = sorted(SortKey::Name, SortDirection::Descending);
    assert!(
        views.update(&local("/m"), |c| *c = view) && !views.update(&local("/m"), |c| *c = view)
    );
    assert!(
        views.update(&local("/m"), |c| c.sort = None)
            && views.is_empty()
            && !views.touch(&local("/m"))
    );

    let def = (
        SortKey::Modified,
        SortDirection::Descending,
        crate::model::NameComparison::default(),
    );
    let oth = (
        SortKey::Size,
        SortDirection::Ascending,
        crate::model::NameComparison::default(),
    );
    let mk = |sort, icons_size| FolderView {
        sort: Some(sort),
        icons_size,
        ..FolderView::default()
    };
    set(&mut views, &local("/a"), mk(def, None));
    set(&mut views, &local("/b"), mk(def, Some(160)));
    set(&mut views, &local("/c"), mk(oth, Some(160)));
    set(&mut views, &local("/d"), mk(oth, Some(96)));
    assert!(
        views.prune_default_sort(def)
            && !views.prune_default_sort(def)
            && views.len() == 3
            && views.view(&local("/b")) == sized(160)
    );
    assert!(
        views.prune_default_icons_size(160)
            && !views.prune_default_icons_size(160)
            && views.len() == 2
            && views.view(&local("/c")) == mk(oth, None)
    );

    let mut lru = FolderViews::default();
    let sz = sorted(SortKey::Size, SortDirection::Ascending);
    set(&mut lru, &local("/trashed"), sz);
    let trashed = lru.take_within(&local("/trashed"));
    for i in 0..FOLDER_VIEWS_LIMIT {
        set(&mut lru, &local(&format!("/f/{i}")), sz);
    }
    assert!(lru.touch(&local("/f/0")));
    set(&mut lru, &local("/f/new"), sz);
    assert!(
        lru.len() == FOLDER_VIEWS_LIMIT
            && lru.view(&local("/f/0")) == sz
            && lru.view(&local("/f/1")) == FolderView::default()
    );
    assert!(
        lru.put_back(trashed)
            && lru.view(&local("/trashed")) == sz
            && lru.view(&local("/f/2")) == FolderView::default()
    );
    let big: String = (0..=FOLDER_VIEWS_LIMIT)
        .map(|i| format!("[[folder]]\npath = \"/l/{i}\"\nicons_size = 64\nused = {i}\n"))
        .collect();
    let (loaded, repaired) = FolderViews::parse(&big).expect("ok");
    assert!(
        repaired
            && loaded.len() == FOLDER_VIEWS_LIMIT
            && loaded.view(&local("/l/0")) == FolderView::default()
    );

    // Cross-process merge, edits watermark, and clear-on-empty.
    let mut ours = parse_clean(&[("/ours", 64, 1), ("/touched", 64, 2), ("/removed", 64, 3)]);
    set(&mut ours, &local("/ours"), view);
    set(&mut ours, &local("/new"), view);
    assert!(ours.touch(&local("/touched")));
    ours.update(&local("/removed"), |v| v.icons_size = None);
    let theirs = parse_clean(&[
        ("/ours", 160, 1),
        ("/touched", 160, 2),
        ("/removed", 64, 3),
        ("/theirs", 160, 4),
    ]);
    let mut merged = ours.merged_over(theirs);
    assert!(
        merged.view(&local("/ours")) == view
            && merged.view(&local("/new")) == view
            && merged.view(&local("/touched")).icons_size == Some(160)
            && merged.view(&local("/removed")) == FolderView::default()
            && merged.view(&local("/theirs")).icons_size == Some(160)
    );
    let later = || parse_clean(&[("/later", 96, 1)]);
    let saving = merged.edits();
    assert!(merged.update(&local("/after"), |v| *v = sized(224)));
    merged.mark_saved_through(saving);
    let rm = merged.merged_over(later());
    assert!(
        rm.view(&local("/after")) == sized(224) && rm.view(&local("/new")) == FolderView::default()
    );
    merged.mark_saved_through(merged.edits());
    assert!(merged.merged_over(later()).same_views(&later()));
    let mut cleared = FolderViews::default();
    cleared.clear();
    set(&mut cleared, &local("/kept"), view);
    let cm = cleared.merged_over(later());
    assert!(cm.view(&local("/later")) == FolderView::default() && cm.view(&local("/kept")) == view);
}

#[test]
fn list_sizes_round_trip_repair_and_prune_apart_from_icons_sizes() {
    let list = |px| FolderView {
        list_size: Some(px),
        ..FolderView::default()
    };
    let both = FolderView {
        icons_size: Some(64),
        ..list(64)
    };
    let mut views = FolderViews::default();
    set(&mut views, &local("/list"), list(64));
    set(&mut views, &local("/both"), both);
    let (loaded, repaired) = FolderViews::parse(&views.to_toml().expect("ok")).expect("ok");
    assert!(!repaired && loaded.same_views(&views));

    for (stored, want) in [
        ("list_size = 4", list(16)),
        ("list_size = 900", list(64)),
        ("list_size = \"big\"\nicons_size = 96", sized(96)),
        ("list_size = \"big\"", FolderView::default()),
    ] {
        let (views, repaired) =
            FolderViews::parse(&format!("[[folder]]\npath = \"/a\"\n{stored}\n")).expect("ok");
        assert!(repaired, "{stored}");
        assert_eq!(views.view(&local("/a")), want, "{stored}");
    }

    assert!(views.prune_default_list_size(64) && !views.prune_default_list_size(64));
    assert_eq!(views.len(), 1);
    assert_eq!(views.view(&local("/both")), sized(64));
}

#[test]
fn relocate_trash_drive_roots_and_removable_path_keys() {
    let mut views = FolderViews::default();
    let first = sorted(SortKey::Size, SortDirection::Ascending);
    let second = sorted(SortKey::Type, SortDirection::Descending);
    let sibling = sorted(SortKey::Modified, SortDirection::Ascending);
    let stale = sorted(SortKey::Name, SortDirection::Descending);
    for (p, v) in [
        ("/photos", first),
        ("/photos/2024", second),
        ("/photos-old", sibling),
        ("/archive", stale),
        ("/archive/old", stale),
    ] {
        set(&mut views, &local(p), v);
    }
    assert!(views.relocate(&local("/photos"), Some(&local("/archive")), false));
    assert!(
        views.view(&local("/archive")) == first
            && views.view(&local("/archive/2024")) == second
            && views.view(&local("/archive/old")) == FolderView::default()
            && views.view(&local("/photos-old")) == sibling
    );

    let backup = volume("1234-ABCD", "backup");
    assert!(
        views.relocate(&local("/archive"), Some(&backup), false)
            && views.view(&volume("1234-ABCD", "backup/2024")) == second
    );
    assert!(
        views.relocate(&backup, Some(&local("/restored")), false)
            && !views.relocate(&local("/missing"), Some(&local("/x")), false)
    );
    set(&mut views, &local("/kept"), stale);
    set(&mut views, &local("/kept/own"), sibling);
    assert!(views.relocate(&local("/restored"), Some(&local("/kept")), true));
    assert!(
        views.view(&local("/kept")) == stale
            && views.view(&local("/kept/2024")) == second
            && views.view(&local("/kept/own")) == sibling
    );

    let mut scoped = FolderViews::default();
    for key in [
        local("/work"),
        local("/work/notes"),
        local("/workshop"),
        volume("1234-ABCD", ""),
        volume("1234-ABCD", "work"),
    ] {
        set(&mut scoped, &key, first);
    }
    let taken = scoped.take_within(&local("/work"));
    assert_eq!((taken.len(), scoped.len()), (2, 3));
    assert!(
        scoped.put_back(taken)
            && scoped.relocate(&local("/work"), None, false)
            && !scoped.has_within(&local("/work"))
            && scoped.has_within(&local("/"))
    );
    for (k, ok) in [
        (volume("1234-ABCD", ""), false),
        (volume("1234-ABCD", "work"), true),
        (local("/workshop"), true),
        (local("/never"), false),
    ] {
        assert_eq!(scoped.may_forget(&k), ok);
    }

    let roots = [
        RemovableRoot {
            uuid: "OUTER".into(),
            path: PathBuf::from("/run/media/me/DRIVE"),
        },
        RemovableRoot {
            uuid: "INNER".into(),
            path: PathBuf::from("/run/media/me/DRIVE/card"),
        },
    ];
    for (path, want) in [
        ("/run/media/me/DRIVE/DCIM/", Some(volume("OUTER", "DCIM"))),
        ("/run/media/me/DRIVE", Some(volume("OUTER", ""))),
        (
            "/run/media/me/DRIVE/card/photos",
            Some(volume("INNER", "photos")),
        ),
        (
            "/run/media/me/DRIVE-2/photos",
            Some(local("/run/media/me/DRIVE-2/photos")),
        ),
        ("/home/me/./Music", Some(local("/home/me/Music"))),
        ("relative", None),
        ("/home/me/../other", None),
    ] {
        assert_eq!(key_for_path(Path::new(path), &roots), want, "{path}");
    }
    assert_eq!(
        key_for_path(Path::new(OsStr::from_bytes(b"/home/me/\xff")), &roots),
        None
    );
}

#[test]
fn mounted_network_folders_are_keyed_by_path_and_gvfs_ones_are_not() {
    in_own_process(
        "settings::folder_views::tests::mounted_network_folders_are_keyed_by_path_and_gvfs_ones_are_not",
        || {
            for (fs_type, point, remembered) in [
                ("cifs", "/mnt/Books", true),
                ("nfs4", "/mnt/Books", true),
                ("fuse.sshfs", "/home/me/server", true),
                ("fuse.rclone", "/home/me/cloud", true),
                ("fuse.gvfsd-fuse", "/run/user/1000/gvfs", false),
            ] {
                mount_watch::publish_for_isolated_test(Some(MountTable::parse(format!(
                    "1 0 8:1 / / rw - ext4 /dev/root rw\n900 1 0:90 / {point} rw - {fs_type} src rw\n"
                ))));
                let folder = format!("{point}/Comics");
                assert_eq!(
                    key_for_location(&Location::local(&folder)),
                    remembered.then(|| local(&folder)),
                    "{fs_type}"
                );
            }
        },
    );
}

#[test]
fn replacement_clears_stale_destination_views() {
    let mut views = FolderViews::default();
    let stale = sorted(SortKey::Name, SortDirection::Descending);
    set(&mut views, &local("/x"), stale);
    set(&mut views, &local("/x/sub"), sized(96));

    assert!(views.relocate(&local("/a"), Some(&local("/x")), false));
    assert_eq!(
        (views.view(&local("/x")), views.view(&local("/x/sub"))),
        (FolderView::default(), FolderView::default())
    );
    assert!(!views.relocate(&local("/a"), Some(&local("/x")), false));

    set(&mut views, &local("/x"), stale);
    assert!(!views.relocate(&local("/x"), Some(&local("/x")), false));
    assert_eq!(views.view(&local("/x")), stale);
    assert!(!views.relocate(&local("/a"), Some(&local("/x")), true));
    assert_eq!(views.view(&local("/x")), stale);
}
