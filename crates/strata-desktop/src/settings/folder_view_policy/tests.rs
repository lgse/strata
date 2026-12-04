// SPDX-License-Identifier: MIT

use super::{
    IconsSizeKept, Prune, icons_size_for, keep_icons_size, remembered_key, set_default_icons_size,
    set_remember_folder_views,
};
use crate::{
    model::{Location, SortDirection, SortKey},
    settings::{
        Preferences,
        folder_views::{FolderViews, key_for_location},
        sort_preferences,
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

    for (remember, want) in [(true, Some(Prune::IconsSize(256))), (false, None)] {
        let mut p = prefs(remember, 96);
        assert_eq!(
            (set_default_icons_size(&mut p, 300), p.icons_thumbnail_size),
            (want, 256)
        );
    }

    let mut on = prefs(false, 112);
    let defaults = Prune::Defaults {
        sort: sort_preferences(&on).sort_options(),
        icons_size: 112,
    };
    assert_eq!(set_remember_folder_views(&mut on, true), Some(defaults));
    assert!(on.remember_folder_views && set_remember_folder_views(&mut on, false).is_none());

    let other = key_for_location(&Location::local("/home/someone/music")).expect("ok");
    let sort = (SortKey::Size, SortDirection::Descending, Default::default());
    let mut views = FolderViews::default();
    views.update(&key, |v| v.icons_size = Some(128));
    views.update(&other, |v| {
        v.icons_size = Some(160);
        v.sort = Some(sort);
    });
    assert!(Prune::IconsSize(128).apply(&mut views) && !Prune::IconsSize(128).apply(&mut views));
    assert_eq!(
        (views.view(&key).icons_size, views.view(&other).icons_size),
        (None, Some(160))
    );
    let prune_all = Prune::Defaults {
        sort,
        icons_size: 160,
    };
    assert!(
        prune_all.apply(&mut views)
            && views.view(&other).sort.is_none()
            && views.view(&other).icons_size.is_none()
    );
    assert!(prune_all.reaches_sorts() && !Prune::IconsSize(1).reaches_sorts());
}
