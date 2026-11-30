// SPDX-License-Identifier: MIT

use std::time::Duration;

use strata_core::model::{Location, SortDirection, SortKey, SortOptions};
use strata_desktop::settings::{
    FolderViewStore,
    folder_views::{FolderViews, key_for_location},
    folder_views_path,
};

use super::{Tick, Timer};
use crate::test_support::{PATIENCE, hosted, hosted_after};

mod relocations;

const SAVE: Duration = Duration::from_millis(500);
const USE: Duration = Duration::from_secs(60);

#[test]
fn a_pending_write_keeps_its_time_unless_a_shorter_wait_is_asked() {
    let mut timer = Timer::default();
    assert_eq!(timer.tick(0.0), Tick::Idle, "nothing asked");

    assert_eq!(
        timer.ask(1.0, USE),
        Some(61.0),
        "a first write, stamped when asked"
    );
    assert_eq!(timer.tick(1.5), Tick::Wait(Duration::from_secs_f64(59.5)));
    assert_eq!(
        timer.ask(2.0, SAVE),
        Some(2.5),
        "a shorter wait replaces it"
    );
    assert_eq!(timer.ask(2.1, USE), None, "a longer wait keeps the time");
    assert_eq!(timer.ask(2.2, SAVE), None, "the same wait keeps the time");
    assert_eq!(timer.tick(2.25), Tick::Wait(Duration::from_millis(250)));
    assert_eq!(timer.tick(2.5), Tick::Due, "due");
    assert_eq!(timer.tick(3.0), Tick::Idle, "a write starts once");

    assert!(timer.ask(4.0, SAVE).is_some());
    timer.clear();
    assert_eq!(
        timer.tick(5.0),
        Tick::Idle,
        "a write started by hand clears the timer"
    );
}

#[test]
fn the_exit_write_saves_a_change_the_timer_has_not_written() {
    hosted(
        "folder_views::tests",
        "the_exit_write_saves_a_change_the_timer_has_not_written",
        |mut host| {
            let folder = tempfile::tempdir().expect("folder");
            let key = key_for_location(&Location::local(folder.path())).expect("a key");
            let changed = key.clone();
            host.runtime().update(move |app, tx| {
                super::change(
                    app,
                    |views| views.update(&changed, |view| view.icons_size = Some(144)),
                    tx,
                );
            });
            let kept = host.app().window.folder_views();
            assert!(
                kept.timer.due.is_some(),
                "the timer's write is still pending"
            );

            super::flush_at_exit(&mut host.runtime().state);
            assert!(host.app().window.folder_views().exiting);
            super::flush_at_exit(&mut host.runtime().state);
            strata_core::storage::writer::flush_at_exit();

            let text = std::fs::read_to_string(folder_views_path()).expect("folder-views.toml");
            let (views, _) = FolderViews::parse(&text).expect("folder views");
            assert_eq!(views.view(&key).icons_size, Some(144));
        },
    );
}

fn sorted_folder() -> std::path::PathBuf {
    strata_core::storage::config_directory().join("sorted")
}

fn make_sorted_folder() {
    let folder = sorted_folder();
    std::fs::create_dir_all(&folder).expect("folder");
    for (name, size) in [("a.txt", 10), ("b.txt", 20), ("c.txt", 30)] {
        std::fs::write(folder.join(name), "x".repeat(size)).expect("file");
    }
}

/// Writes `folder-views.toml` with `folder`'s sort, as an earlier session saved it.
fn seed_folder_sort(folder: &std::path::Path, sort: SortOptions) {
    let key = key_for_location(&Location::local(folder)).expect("a key");
    let mut views = FolderViews::default();
    views.update(&key, |view| view.sort = Some(sort));
    let path = folder_views_path();
    std::fs::create_dir_all(path.parent().expect("a folder")).expect("config folder");
    std::fs::write(path, views.to_toml().expect("toml")).expect("folder views");
}

/// The sort `folder-views.toml` holds for `folder`.
fn folder_sort_saved(folder: &std::path::Path) -> Option<Option<SortOptions>> {
    let text = std::fs::read_to_string(folder_views_path()).ok()?;
    let (views, _) = FolderViews::parse(&text).ok()?;
    let key = key_for_location(&Location::local(folder))?;
    Some(views.view(&key).sort)
}

/// The names column `depth` lists, in its order.
fn listed(host: &crate::host::offscreen::Offscreen, depth: usize) -> Vec<String> {
    let browser = &host.app().browser;
    (0..)
        .map_while(|position| browser.entry_at(depth, position))
        .map(|entry| entry.display_name)
        .collect()
}

#[test]
fn a_saved_folder_sort_applies_on_its_first_column() {
    let size_down = (SortKey::Size, SortDirection::Descending, Default::default());
    hosted_after(
        "folder_views::tests",
        "a_saved_folder_sort_applies_on_its_first_column",
        || {
            make_sorted_folder();
            seed_folder_sort(&sorted_folder(), size_down);
        },
        |mut host| {
            host.app().open(Location::local(sorted_folder()));
            let made = host
                .app()
                .browser
                .column_preferences(0)
                .expect("the column");
            assert_eq!(
                made.sort_options(),
                size_down,
                "the column is made in its sort"
            );

            let first = host.run_until(PATIENCE, |host| !listed(host, 0).is_empty());
            assert!(first, "nothing listed");
            let rows = listed(&host, 0);
            let order = ["c.txt", "b.txt", "a.txt"];
            assert!(
                order
                    .iter()
                    .filter(|name| rows.iter().any(|row| row == *name))
                    .eq(rows.iter()),
                "the first rows listed are in the saved order: {rows:?}"
            );
            let whole = host.run_until(PATIENCE, |host| listed(host, 0).len() == 3);
            assert!(whole, "the folder listed whole");
            assert_eq!(listed(&host, 0), ["c.txt", "b.txt", "a.txt"]);
            let owed = host.run_until(PATIENCE, |host| {
                host.app().window.folder_views().timer.due.is_some()
            });
            assert!(owed, "opening a remembered folder owes a write");
        },
    );
}

#[test]
fn a_sort_chosen_in_a_remembered_folder_is_kept_for_it() {
    let size_down = (SortKey::Size, SortDirection::Descending, Default::default());
    hosted_after(
        "folder_views::tests",
        "a_sort_chosen_in_a_remembered_folder_is_kept_for_it",
        make_sorted_folder,
        |mut host| {
            host.app().open(Location::local(sorted_folder()));
            let whole = host.run_until(PATIENCE, |host| listed(host, 0).len() == 3);
            assert!(whole, "the folder listed whole");

            let browser = host.app().browser.clone();
            browser.set_sort(0, SortKey::Size, SortDirection::Descending);

            let kept = host.run_until(PATIENCE, |_| {
                folder_sort_saved(&sorted_folder()) == Some(Some(size_down))
            });
            assert!(
                kept,
                "folder-views.toml holds {:?}",
                folder_sort_saved(&sorted_folder())
            );
            let default = crate::shell::preferences(host.app());
            assert_eq!(
                strata_desktop::settings::sort_preferences(default).sort_key,
                SortKey::Name,
                "the default sort is left alone"
            );
        },
    );
}

#[test]
fn the_windows_of_a_process_share_one_store() {
    use crate::{
        host::offscreen::Offscreen,
        shell,
        startup::{self, UiThread},
        test_support::in_own_process,
    };
    let size_down = (SortKey::Size, SortDirection::Descending, Default::default());
    in_own_process(
        "folder_views::tests::the_windows_of_a_process_share_one_store",
        &[],
        || {
            make_sorted_folder();
            let ui = UiThread::claim().expect("the UI thread");
            let mut first = Offscreen::new(ui, startup::load_settings());
            let mut second = Offscreen::new(ui, shell::share_settings(first.app()));
            for host in [&mut first, &mut second] {
                host.app().open(Location::local(sorted_folder()));
                let whole = host.run_until(PATIENCE, |host| listed(host, 0).len() == 3);
                assert!(whole, "the folder listed whole");
            }
            let before = super::revision(second.app());

            first
                .app()
                .browser
                .set_sort(0, SortKey::Size, SortDirection::Descending);
            let key = key_for_location(&Location::local(sorted_folder())).expect("a key");
            let kept = first.run_until(PATIENCE, |host| {
                super::views(host.app()).view(&key).sort == Some(size_down)
            });
            assert!(kept, "the first window keeps the sort");

            let followed = second.run_until(PATIENCE, |host| {
                listed(host, 0) == ["c.txt", "b.txt", "a.txt"]
            });
            assert!(followed, "the second window lists {:?}", listed(&second, 0));
            assert_ne!(
                super::revision(second.app()),
                before,
                "the second window's views move"
            );
            let key = key_for_location(&Location::local(sorted_folder())).expect("a key");
            assert_eq!(super::views(second.app()).view(&key).sort, Some(size_down));
            assert_eq!(
                folder_sort_saved(&sorted_folder()),
                None,
                "nothing was written yet"
            );
        },
    );
}

#[test]
fn remember_folder_views_and_per_folder_sorts_propagate_across_windows_and_parked_tabs() {
    use crate::{
        host::offscreen::Offscreen,
        shell::{self, tabs},
        startup::{self, UiThread},
        test_support::in_own_process,
    };

    let size_down = (SortKey::Size, SortDirection::Descending, Default::default());
    in_own_process(
        "folder_views::tests::remember_folder_views_and_per_folder_sorts_propagate_across_windows_and_parked_tabs",
        &[],
        || {
            make_sorted_folder();
            seed_folder_sort(&sorted_folder(), size_down);
            let ui = UiThread::claim().expect("the UI thread");
            let mut first = Offscreen::new(ui, startup::load_settings());
            let mut second = Offscreen::new(ui, shell::share_settings(first.app()));
            let target = Location::local(sorted_folder());

            for host in [&mut first, &mut second] {
                host.app().open(target.clone());
                assert!(
                    host.run_until(PATIENCE, |h| listed(h, 0) == ["c.txt", "b.txt", "a.txt"]),
                    "folder opens with saved per-folder sort"
                );
            }

            // Open a second tab in `second` so tab 1 (showing `sorted_folder`) becomes parked.
            let parked_tab = tabs::shown_tab(second.app());
            second.runtime().update({
                let target = target.clone();
                move |app, tx| {
                    tabs::open(app, Some(target), 1, tx);
                }
            });
            assert!(
                second.run_until(PATIENCE, |h| listed(h, 0) == ["c.txt", "b.txt", "a.txt"]),
                "new active tab opens with saved per-folder sort"
            );

            let parked_listed = |host: &Offscreen| -> Vec<String> {
                let browser = tabs::tab_browser(host.app(), parked_tab).expect("parked tab");
                (0..)
                    .map_while(|pos| browser.entry_at(0, pos))
                    .map(|entry| entry.display_name)
                    .collect()
            };

            // Turning remember_folder_views off in first window detaches the folder-sort resolver
            // in the sibling window's active and parked tabs (reopening the folder uses the default).
            first.runtime().update(|app, tx| {
                super::set_remember(app, false, tx);
            });
            assert!(
                second.run_until(PATIENCE, |h| {
                    !shell::preferences(h.app()).remember_folder_views
                }),
                "sibling window receives remember_folder_views = false"
            );
            let other = Location::local(sorted_folder().parent().expect("parent folder"));
            second.app().open(other.clone());
            tabs::tab_browser(second.app(), parked_tab)
                .expect("parked tab")
                .navigate(other);
            second.app().open(target.clone());
            tabs::tab_browser(second.app(), parked_tab)
                .expect("parked tab")
                .navigate(target.clone());
            assert!(
                second.run_until(PATIENCE, |h| {
                    listed(h, 0) == ["a.txt", "b.txt", "c.txt"]
                        && parked_listed(h) == ["a.txt", "b.txt", "c.txt"]
                }),
                "with remember_folder_views off, sibling active and parked tabs ignore saved per-folder sort"
            );

            // Turning remember_folder_views back on restores saved per-folder sort live in active and parked tabs.
            first.runtime().update(|app, tx| {
                super::set_remember(app, true, tx);
            });
            assert!(
                second.run_until(PATIENCE, |h| {
                    shell::preferences(h.app()).remember_folder_views
                        && listed(h, 0) == ["c.txt", "b.txt", "a.txt"]
                        && parked_listed(h) == ["c.txt", "b.txt", "a.txt"]
                }),
                "re-enabling remember_folder_views restores active and parked tabs in sibling window"
            );

            // Changing per-folder sort in first window updates both active and parked tabs in second window.
            first
                .app()
                .browser
                .set_sort(0, SortKey::Size, SortDirection::Ascending);
            assert!(
                first.run_until(PATIENCE, |h| listed(h, 0) == ["a.txt", "b.txt", "c.txt"]),
                "first window adopts new per-folder sort"
            );
            assert!(
                second.run_until(PATIENCE, |h| {
                    listed(h, 0) == ["a.txt", "b.txt", "c.txt"]
                        && parked_listed(h) == ["a.txt", "b.txt", "c.txt"]
                }),
                "per-folder sort change propagates live to active and parked tabs in sibling window"
            );
        },
    );
}

#[test]
fn forget_all_clears_unmerged_entries_on_disk_when_in_memory_views_are_empty() {
    let size_down = (SortKey::Size, SortDirection::Descending, Default::default());
    hosted(
        "folder_views::tests",
        "forget_all_clears_unmerged_entries_on_disk_when_in_memory_views_are_empty",
        |mut host| {
            let outside = tempfile::tempdir().expect("external folder");
            let outside_key = key_for_location(&Location::local(outside.path())).expect("a key");
            assert!(
                super::views(host.app()).is_empty(),
                "store starts empty in memory"
            );

            // Simulate another Strata process saving a folder view before this process merges it.
            let mut external = FolderViews::default();
            external.update(&outside_key, |view| {
                view.sort = Some(size_down);
                view.icons_size = Some(128);
            });
            let path = folder_views_path();
            std::fs::create_dir_all(path.parent().expect("state directory"))
                .expect("state directory");
            std::fs::write(&path, external.to_toml().expect("toml"))
                .expect("external folder views");

            let on_disk = FolderViews::parse(&std::fs::read_to_string(&path).expect("saved toml"))
                .expect("valid toml")
                .0;
            assert!(!on_disk.is_empty(), "external entry exists on disk");
            assert!(
                super::views(host.app()).is_empty(),
                "external entry is not yet merged into memory"
            );

            host.runtime().update(super::forget_all);
            assert!(
                host.app().window.folder_views().timer.due.is_some(),
                "forget_all must schedule a disk write even when in-memory views are empty"
            );

            let saved = host.run_until(PATIENCE, |host| !super::views(host.app()).has_unsaved());
            assert!(saved, "scheduled forget_all write completed");

            assert!(
                super::views(host.app()).is_empty(),
                "external entry was not merged back into memory"
            );
            let reloaded = FolderViewStore::load();
            assert!(
                reloaded.views().is_empty(),
                "subsequent loads see zero saved folder views on disk"
            );
        },
    );
}

#[test]
fn forget_all_clears_in_memory_and_saved_views_when_non_empty() {
    let size_down = (SortKey::Size, SortDirection::Descending, Default::default());
    hosted_after(
        "folder_views::tests",
        "forget_all_clears_in_memory_and_saved_views_when_non_empty",
        || {
            make_sorted_folder();
            seed_folder_sort(&sorted_folder(), size_down);
        },
        |mut host| {
            host.app().open(Location::local(sorted_folder()));
            assert!(
                host.run_until(PATIENCE, |h| listed(h, 0) == ["c.txt", "b.txt", "a.txt"]),
                "folder opens with saved per-folder sort"
            );
            assert!(super::has_saved(host.app()));
            assert_eq!(folder_sort_saved(&sorted_folder()), Some(Some(size_down)));

            host.runtime().update(super::forget_all);
            assert!(
                super::views(host.app()).is_empty(),
                "in-memory views are cleared immediately"
            );
            assert!(
                host.app().window.folder_views().timer.due.is_some(),
                "disk write is scheduled"
            );

            let cleared = host.run_until(PATIENCE, |h| {
                !super::views(h.app()).has_unsaved() && listed(h, 0) == ["a.txt", "b.txt", "c.txt"]
            });
            assert!(
                cleared,
                "saved file cleared and open column returned to default sort"
            );

            assert!(super::views(host.app()).is_empty());
            assert!(
                FolderViewStore::load().views().is_empty(),
                "subsequent loads see zero saved folder views on disk"
            );
        },
    );
}
