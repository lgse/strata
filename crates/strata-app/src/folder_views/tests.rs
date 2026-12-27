// SPDX-License-Identifier: MIT

use std::time::Duration;

use strata_core::model::{Location, SortDirection, SortKey, SortOptions};
use strata_desktop::settings::{
    FolderViewStore,
    folder_views::{FolderViews, key_for_location},
    folder_views_path,
};

use strata_fs::adapters::private_volumes;

use super::{Tick, Timer};
use crate::{
    host::offscreen::Offscreen,
    shell::{self, tabs},
    startup::{self, UiThread},
    test_support::{PATIENCE, in_own_process},
};

mod relocations;

fn sorted_folder() -> std::path::PathBuf {
    strata_core::storage::config_directory().join("sorted")
}

fn seed_sort(folder: &std::path::Path, sort: SortOptions) {
    let key = key_for_location(&Location::local(folder)).expect("key");
    let mut views = FolderViews::default();
    views.update(&key, |v| v.sort = Some(sort));
    let path = folder_views_path();
    std::fs::create_dir_all(path.parent().expect("dir")).expect("mkdir");
    std::fs::write(path, views.to_toml().expect("toml")).expect("w");
}

fn sort_saved(folder: &std::path::Path) -> Option<Option<SortOptions>> {
    let (v, _) = FolderViews::parse(&std::fs::read_to_string(folder_views_path()).ok()?).ok()?;
    Some(v.view(&key_for_location(&Location::local(folder))?).sort)
}

fn listed(host: &Offscreen, depth: usize) -> Vec<String> {
    let b = &host.app().browser;
    (0..)
        .map_while(|p| b.entry_at(depth, p))
        .map(|e| e.display_name)
        .collect()
}

#[test]
fn folder_views_timer_persistence_forget_all_exit_flush_and_cross_window_sync() {
    let mut t = Timer::default();
    assert_eq!(t.tick(0.0), Tick::Idle);
    assert_eq!(t.ask(1.0, Duration::from_secs(60)), Some(61.0));
    assert_eq!(t.ask(2.0, Duration::from_millis(500)), Some(2.5));
    assert_eq!(t.ask(2.1, Duration::from_secs(60)), None);
    assert_eq!(
        (t.tick(2.25), t.tick(2.5), t.tick(3.0)),
        (
            Tick::Wait(Duration::from_millis(250)),
            Tick::Due,
            Tick::Idle
        )
    );
    assert!(t.ask(4.0, Duration::from_millis(500)).is_some());
    t.clear();
    assert_eq!(t.tick(5.0), Tick::Idle);

    let size_down = (SortKey::Size, SortDirection::Descending, Default::default());
    let name_down = (SortKey::Name, SortDirection::Descending, Default::default());
    in_own_process(
        "folder_views::tests::folder_views_timer_persistence_forget_all_exit_flush_and_cross_window_sync",
        &[],
        || {
            let dir = sorted_folder();
            std::fs::create_dir_all(&dir).expect("folder");
            for (n, sz) in [("a.txt", 10), ("b.txt", 20), ("c.txt", 30)] {
                std::fs::write(dir.join(n), "x".repeat(sz)).expect("w");
            }
            seed_sort(&dir, size_down);
            let ui = UiThread::claim().expect("ui");
            let mut host = Offscreen::new(ui, startup::load_settings());
            let target = Location::local(&dir);

            // 1) Pre-saved sort loads immediately, updates without changing global default, forget_all clears disk+mem, exit flush persists.
            host.app().open(target.clone());
            assert_eq!(
                host.app()
                    .browser
                    .column_preferences(0)
                    .expect("col")
                    .sort_options(),
                size_down
            );
            assert!(host.run_until(PATIENCE, |h| listed(h, 0) == ["c.txt", "b.txt", "a.txt"]));

            host.app()
                .browser
                .set_sort(0, SortKey::Name, SortDirection::Descending);
            assert!(host.run_until(PATIENCE, |_| sort_saved(&dir) == Some(Some(name_down))));
            assert_eq!(
                strata_desktop::settings::sort_preferences(shell::preferences(host.app())).sort_key,
                SortKey::Name
            );

            let outside = tempfile::tempdir().expect("ext");
            seed_sort(outside.path(), size_down);
            host.runtime().update(super::forget_all);
            assert!(
                host.run_until(PATIENCE, |h| !super::views(h.app()).has_unsaved()
                    && listed(h, 0) == ["a.txt", "b.txt", "c.txt"])
            );
            assert!(FolderViewStore::load().views().is_empty());

            let key = key_for_location(&Location::local(outside.path())).expect("key");
            let k = key.clone();
            host.runtime().update(move |a, tx| {
                super::change(a, |v| v.update(&k, |e| e.icons_size = Some(144)), tx)
            });
            super::flush_at_exit(&mut host.runtime().state);
            super::flush_at_exit(&mut host.runtime().state);
            strata_core::storage::writer::flush_at_exit();
            let (views, _) =
                FolderViews::parse(&std::fs::read_to_string(folder_views_path()).expect("toml"))
                    .expect("parse");
            assert_eq!(views.view(&key).icons_size, Some(144));

            // 2) Shared in-memory store updates sibling active & parked tabs live and propagates remember_folder_views.
            host.runtime().update(super::forget_all);
            assert!(host.run_until(PATIENCE, |h| !super::views(h.app()).has_unsaved()));
            let mut second = Offscreen::new(ui, shell::share_settings(host.app()));
            second.app().open(target.clone());
            assert!(second.run_until(PATIENCE, |h| listed(h, 0).len() == 3));
            let parked_tab = tabs::shown_tab(second.app());
            let t = target.clone();
            second.runtime().update(move |a, tx| {
                tabs::open(a, Some(t), 1, tx);
            });
            assert!(second.run_until(PATIENCE, |h| listed(h, 0).len() == 3));
            let parked = |h: &Offscreen| -> Vec<String> {
                let b = tabs::tab_browser(h.app(), parked_tab).expect("parked");
                (0..)
                    .map_while(|p| b.entry_at(0, p))
                    .map(|e| e.display_name)
                    .collect()
            };

            let rev0 = super::revision(second.app());
            host.app()
                .browser
                .set_sort(0, SortKey::Size, SortDirection::Descending);
            assert!(host.run_until(PATIENCE, |h| listed(h, 0) == ["c.txt", "b.txt", "a.txt"]));
            let tkey = key_for_location(&target).expect("key");
            assert!(
                second.run_until(PATIENCE, |h| listed(h, 0) == ["c.txt", "b.txt", "a.txt"]
                    && parked(h) == ["c.txt", "b.txt", "a.txt"])
            );
            assert!(
                super::revision(second.app()) != rev0
                    && super::views(second.app()).view(&tkey).sort == Some(size_down)
            );
            assert_eq!(sort_saved(&dir), Some(None));

            host.runtime()
                .update(|a, tx| super::set_remember(a, false, tx));
            assert!(second.run_until(PATIENCE, |h| {
                !shell::preferences(h.app()).remember_folder_views
            }));
            let other = Location::local(dir.parent().expect("parent"));
            second.app().open(other.clone());
            tabs::tab_browser(second.app(), parked_tab)
                .unwrap()
                .navigate(other);
            second.app().open(target.clone());
            tabs::tab_browser(second.app(), parked_tab)
                .unwrap()
                .navigate(target);
            assert!(
                second.run_until(PATIENCE, |h| listed(h, 0) == ["a.txt", "b.txt", "c.txt"]
                    && parked(h) == ["a.txt", "b.txt", "c.txt"])
            );

            host.runtime()
                .update(|a, tx| super::set_remember(a, true, tx));
            assert!(
                second.run_until(PATIENCE, |h| listed(h, 0) == ["c.txt", "b.txt", "a.txt"]
                    && parked(h) == ["c.txt", "b.txt", "a.txt"])
            );
        },
    );
}

#[test]
fn a_private_volumes_folder_sort_is_saved_on_the_volume_and_forgotten_while_it_is_locked() {
    let name_down = (SortKey::Name, SortDirection::Descending, Default::default());
    in_own_process(
        "folder_views::tests::a_private_volumes_folder_sort_is_saved_on_the_volume_and_forgotten_while_it_is_locked",
        &[],
        || {
            let volume = tempfile::tempdir().expect("volume");
            for name in ["a.txt", "b.txt"] {
                std::fs::write(volume.path().join(name), "x").expect("w");
            }
            let key = key_for_location(&Location::local(volume.path())).expect("key");
            let on_volume = volume
                .path()
                .join(format!(".strata-{}", rustix::process::geteuid().as_raw()))
                .join("folder-views.toml");
            let kept_on_volume = || {
                let saved = std::fs::read_to_string(&on_volume).ok()?;
                FolderViews::parse_in(&saved, Some(volume.path()))
                    .ok()?
                    .0
                    .view(&key)
                    .sort
            };
            let remembered = |host: &Offscreen| super::views(host.app()).view(&key).sort;

            let unlocked = private_volumes::declare_for_test(volume.path());
            let ui = UiThread::claim().expect("ui");
            let mut host = Offscreen::new(ui, startup::load_settings());
            host.app().open(Location::local(volume.path()));
            assert!(host.run_until(PATIENCE, |h| listed(h, 0) == ["a.txt", "b.txt"]));
            host.app()
                .browser
                .set_sort(0, SortKey::Name, SortDirection::Descending);
            assert!(host.run_until(PATIENCE, |_| kept_on_volume() == Some(name_down)));
            let saved = std::fs::read_to_string(&on_volume).expect("saved");
            assert!(
                saved.contains("path = \"\"")
                    && !saved.contains(volume.path().to_str().expect("utf-8")),
                "the volume's root is named from itself: {saved}"
            );
            strata_core::storage::writer::settle();
            assert_eq!(
                sort_saved(volume.path()).flatten(),
                None,
                "on the system disk"
            );

            drop(unlocked);
            assert!(host.run_until(PATIENCE, |h| remembered(h).is_none()));

            let _unlocked = private_volumes::declare_for_test(volume.path());
            assert!(host.run_until(PATIENCE, |h| remembered(h) == Some(name_down)));
        },
    );
}
