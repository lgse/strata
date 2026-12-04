// SPDX-License-Identifier: MIT

use super::{
    DefaultSort, SortKept, folder_sort, forget_folder_sort, keep_folder_sort,
    set_default_sort_options,
};
use crate::{
    model::{FolderSort, Location, NameComparison, SortDirection, SortKey, SortOptions},
    settings::{
        Preferences,
        folder_views::{FolderViews, key_for_location},
        sort_preferences,
    },
};

fn prefs(remember: bool) -> Preferences {
    Preferences {
        remember_folder_views: remember,
        ..Preferences::default()
    }
}

fn sort(key: SortKey, direction: SortDirection) -> SortOptions {
    (key, direction, NameComparison::default())
}

#[test]
fn resolve_keep_forget_and_default_pruning() {
    let local = Location::local("/home/someone/pictures");
    let remote = Location::uri("sftp://host/pictures");
    let key = key_for_location(&local).expect("ok");
    let size_down = sort(SortKey::Size, SortDirection::Descending);
    let default = sort_preferences(&prefs(true)).sort_options();

    let mut views = FolderViews::default();
    assert_eq!(
        folder_sort(&mut views, &key, true),
        (FolderSort::Default, false)
    );
    views.update(&key, |v| v.sort = Some(size_down));
    let saved = FolderSort::Saved(SortKey::Size, SortDirection::Descending, Default::default());
    assert_eq!(folder_sort(&mut views, &key, false), (saved, false));
    let edits = views.edits();
    assert!(folder_sort(&mut views, &key, true) == (saved, true) && views.edits() > edits);

    let kept = |s| {
        Some(SortKept {
            key: key.clone(),
            sort: s,
        })
    };
    assert_eq!(
        keep_folder_sort(&prefs(true), &local, size_down),
        kept(Some(size_down))
    );
    assert_eq!(keep_folder_sort(&prefs(true), &local, default), kept(None));
    assert_eq!(
        keep_folder_sort(
            &prefs(true),
            &local,
            sort(SortKey::DeviceOrder, SortDirection::Ascending)
        ),
        None
    );
    assert_eq!(
        keep_folder_sort(
            &prefs(true),
            &local,
            sort(SortKey::Recency, SortDirection::Descending)
        ),
        None
    );
    assert_eq!(keep_folder_sort(&prefs(false), &local, size_down), None);
    assert_eq!(keep_folder_sort(&prefs(true), &remote, size_down), None);

    assert!(
        forget_folder_sort(&prefs(true), &local)
            .expect("ok")
            .apply(&mut views)
            && views.view(&key).sort.is_none()
    );
    assert!(
        forget_folder_sort(&prefs(false), &local).is_none()
            && forget_folder_sort(&prefs(true), &remote).is_none()
    );

    let mut unchanged = prefs(true);
    assert_eq!(
        set_default_sort_options(
            &mut unchanged,
            sort(SortKey::DeviceOrder, SortDirection::Ascending)
        ),
        DefaultSort::Unstorable
    );
    assert_eq!(unchanged, prefs(true));

    let mut off = prefs(false);
    assert_eq!(
        set_default_sort_options(&mut off, size_down),
        DefaultSort::Stored(None)
    );
    assert_eq!(sort_preferences(&off).sort_options(), size_down);

    let other = key_for_location(&Location::local("/home/someone/music")).expect("ok");
    views.update(&key, |v| v.sort = Some(size_down));
    views.update(&other, |v| {
        v.sort = Some(sort(SortKey::Type, SortDirection::Ascending))
    });
    let mut on = prefs(true);
    let DefaultSort::Stored(Some(prune)) = set_default_sort_options(&mut on, size_down) else {
        panic!("expected prune");
    };
    assert!(
        prune.apply(&mut views)
            && views.view(&key).sort.is_none()
            && views.view(&other).sort.is_some()
    );
}
