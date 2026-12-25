// SPDX-License-Identifier: MIT

use super::{
    IconsSizeKept, ListSizeKept, ViewModeKept, icons_size_for, keep_icons_size, keep_list_size,
    keep_view_mode, list_size_for, remembered_key, set_remember_folder_views, view_mode_for,
};
use crate::{
    model::{Location, SortDirection, SortKey},
    settings::{
        Preferences,
        folder_views::{FolderView, FolderViews, key_for_location},
    },
};

fn prefs(remember: bool, default_size: i32) -> Preferences {
    Preferences {
        remember_folder_views: remember,
        icons_thumbnail_size: default_size,
        ..Preferences::default()
    }
}

#[test]
fn icons_size_resolution_keep_and_prune_policies() {
    let local = Location::local("/home/someone/pictures");
    let remote = Location::uri("sftp://host/pictures");
    let key = key_for_location(&local).expect("ok");

    for (remember, loc, own, want) in [
        (true, Some(&local), Some(128), 128),
        (true, Some(&local), None, 96),
        (false, Some(&local), Some(128), 96),
        (true, Some(&remote), Some(128), 96),
        (true, None, Some(128), 96),
    ] {
        let p = prefs(remember, 96);
        let mut read = false;
        assert_eq!(
            icons_size_for(&p, loc, |_| {
                read = true;
                own
            }),
            want
        );
        assert_eq!(read, loc.and_then(|l| remembered_key(&p, l)).is_some());
    }

    let check_keep =
        |rem, loc, sz, want| assert_eq!(keep_icons_size(&prefs(rem, 96), loc, sz), want);
    check_keep(false, Some(&local), 128, IconsSizeKept::Default(128));
    check_keep(false, Some(&local), 999, IconsSizeKept::Default(256));
    check_keep(
        true,
        Some(&local),
        128,
        IconsSizeKept::Folder(key.clone(), Some(128)),
    );
    check_keep(
        true,
        Some(&local),
        96,
        IconsSizeKept::Folder(key.clone(), None),
    );
    check_keep(
        true,
        Some(&local),
        8,
        IconsSizeKept::Folder(key.clone(), Some(32)),
    );
    check_keep(true, Some(&remote), 128, IconsSizeKept::Shown);
    check_keep(true, None, 128, IconsSizeKept::Shown);

    let other = key_for_location(&Location::local("/home/someone/music")).expect("ok");
    let sort = (SortKey::Size, SortDirection::Descending, Default::default());
    let mut views = FolderViews::default();
    views.update(&key, |v| v.icons_size = Some(128));
    views.update(&other, |v| {
        v.icons_size = Some(160);
        v.sort = Some(sort);
    });
    let mut p = Preferences {
        sort_key: "size".into(),
        sort_direction: "descending".into(),
        ..prefs(true, 160)
    };
    assert!(set_remember_folder_views(&mut p, false).is_none());
    let prune = set_remember_folder_views(&mut p, true).expect("ok");
    assert!(prune.apply(&mut views) && !prune.apply(&mut views));
    assert_eq!(views.view(&other), FolderView::default());
    assert_eq!(views.view(&key).icons_size, Some(128));
}

#[test]
fn list_size_resolution_keep_and_prune_policies() {
    let local = Location::local("/home/someone/pictures");
    let remote = Location::uri("sftp://host/pictures");
    let key = key_for_location(&local).expect("ok");
    let list_prefs = |remember, list_thumbnail_size| Preferences {
        list_thumbnail_size,
        ..prefs(remember, 96)
    };

    for (remember, loc, default, own, want) in [
        (true, Some(&local), Some(24), Some(40), Some(40)),
        (true, Some(&local), Some(24), None, Some(24)),
        (true, Some(&local), None, None, None),
        (false, Some(&local), None, Some(40), None),
        (true, Some(&remote), Some(24), Some(40), Some(24)),
        (true, None, Some(24), Some(40), Some(24)),
    ] {
        assert_eq!(
            list_size_for(&list_prefs(remember, default), loc, |_| own),
            want
        );
    }

    let folder = |own| ListSizeKept::Folder(key.clone(), own);
    for (remember, loc, default, size, want) in [
        (
            false,
            Some(&local),
            None,
            Some(999),
            ListSizeKept::Default(Some(64)),
        ),
        (
            false,
            Some(&local),
            Some(24),
            None,
            ListSizeKept::Default(None),
        ),
        (true, Some(&local), None, Some(40), folder(Some(40))),
        (true, Some(&local), Some(24), Some(24), folder(None)),
        (true, Some(&local), Some(16), Some(2), folder(None)),
        (true, Some(&local), Some(24), None, folder(None)),
        (true, Some(&remote), None, Some(40), ListSizeKept::Shown),
        (true, None, None, Some(40), ListSizeKept::Shown),
    ] {
        assert_eq!(
            keep_list_size(&list_prefs(remember, default), loc, size),
            want
        );
    }

    let mut views = FolderViews::default();
    let mut remembered = |default| {
        views.update(&key, |v| {
            (v.icons_size, v.list_size) = (Some(128), Some(40));
        });
        let prune = set_remember_folder_views(&mut list_prefs(false, default), true).expect("ok");
        (prune.apply(&mut views), views.view(&key).list_size)
    };
    assert_eq!(remembered(None), (false, Some(40)));
    assert_eq!(remembered(Some(40)), (true, None));
    assert_eq!(views.view(&key).icons_size, Some(128));
}

#[test]
fn view_mode_resolution_and_keep_policies() {
    let local = Location::local("/home/someone/pictures");
    let remote = Location::uri("sftp://host/pictures");
    let key = key_for_location(&local).expect("ok");
    let view_prefs = |remember| Preferences {
        remember_folder_view_modes: remember,
        browser_mode: "list".into(),
        ..Preferences::default()
    };

    for (remember, loc, own, want) in [
        (true, &local, Some("icons"), "icons"),
        (true, &local, None, "list"),
        (false, &local, Some("icons"), "list"),
        (true, &remote, Some("icons"), "list"),
    ] {
        assert_eq!(view_mode_for(&view_prefs(remember), loc, |_| own), want);
    }

    let folder = |own| ViewModeKept::Folder(key.clone(), own);
    for (remember, loc, mode, want) in [
        (false, Some(&local), "icons", ViewModeKept::Default),
        (true, Some(&local), "icons", folder(Some("icons"))),
        (true, Some(&local), "list", folder(None)),
        (true, Some(&remote), "icons", ViewModeKept::Shown),
        (true, None, "icons", ViewModeKept::Shown),
    ] {
        assert_eq!(keep_view_mode(&view_prefs(remember), loc, mode), want);
    }
}
