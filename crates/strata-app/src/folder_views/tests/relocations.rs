// SPDX-License-Identifier: MIT

use std::{collections::HashSet, fs, os::unix::fs::MetadataExt, path::Path, time::Duration};

use rustix::fs::FileType;
use strata_core::model::{Location, NameComparison, SortDirection, SortKey, SortOptions};
use strata_desktop::settings::{
    folder_views::{FolderView, FolderViews, key_for_location},
    folder_views_path,
};
use strata_fs::{
    adapters::{FsOp, FsQuirks, Quirks},
    services::{Evidence, IdentityTraits, InodeNumbers, ItemIdentity, TypedPath},
};
use strata_test_support::Gate;

use super::super::{
    change_sorts, flush_at_exit, forget_missing_folder, forget_within, relocate, restore, revision,
    set_remember, sorts_revision, views,
};
use super::listed;
use crate::{
    App,
    commands::{On, run},
    host::offscreen::Offscreen,
    icons, shell,
    startup::{self, UiThread},
    test_support::{PATIENCE, hosted, in_own_process},
};

const MODULE: &str = "folder_views::tests::relocations";

#[derive(Clone, Copy)]
enum ItemStep {
    Relocate {
        from: &'static str,
        to: Option<&'static str>,
        merged: bool,
    },
    Forget {
        root: &'static str,
        trashed: Option<TrashMount>,
    },
    Restore(&'static str),
    RestoreRenumbered(&'static str),
    /// Puts a different folder at `path`, keeping the original alive elsewhere.
    ReplaceOnDisk(&'static str),
}

#[derive(Clone, Copy)]
enum TrashMount {
    KeepsNumbers,
    RenewsNumbers,
    RenewsNumbersWithoutBirths,
    RenewsNumbersInOneBirthTick,
}

#[derive(Clone, Copy, Eq, PartialEq, Debug)]
enum Tag {
    Red,
    Blue,
    Green,
}

fn view_for(tag: Option<Tag>) -> FolderView {
    match tag {
        Some(Tag::Red) => FolderView {
            sort: Some((
                SortKey::Type,
                SortDirection::Ascending,
                NameComparison::default(),
            )),
            icons_size: Some(128),
        },
        Some(Tag::Blue) => FolderView {
            sort: Some((
                SortKey::Modified,
                SortDirection::Ascending,
                NameComparison::default(),
            )),
            icons_size: Some(96),
        },
        Some(Tag::Green) => FolderView {
            sort: Some((
                SortKey::Name,
                SortDirection::Descending,
                NameComparison::default(),
            )),
            icons_size: Some(160),
        },
        None => FolderView::default(),
    }
}

fn synthetic_identity(path: &Path, mount: TrashMount, renumbered: bool) -> ItemIdentity {
    let metadata = fs::symlink_metadata(path).expect("identity");
    let numbers = match mount {
        TrashMount::KeepsNumbers => InodeNumbers::Kept,
        TrashMount::RenewsNumbers
        | TrashMount::RenewsNumbersWithoutBirths
        | TrashMount::RenewsNumbersInOneBirthTick => InodeNumbers::Renewed,
    };
    let born = match mount {
        TrashMount::RenewsNumbersInOneBirthTick => 1,
        _ => metadata.ino() as i64,
    };
    ItemIdentity {
        evidence: Evidence {
            device: metadata.dev(),
            inode: metadata.ino() + u64::from(renumbered),
            kind: FileType::Directory,
            birth: (!matches!(mount, TrashMount::RenewsNumbersWithoutBirths)).then_some((born, 0)),
            handle: None,
            attributes: None,
        },
        traits: IdentityTraits {
            numbers,
            ..IdentityTraits::default()
        },
    }
}

fn saved_view(path: &Path) -> FolderView {
    let Some(key) = key_for_location(&Location::local(path)) else {
        return FolderView::default();
    };
    let Ok(text) = fs::read_to_string(folder_views_path()) else {
        return FolderView::default();
    };
    let Ok((saved, _)) = FolderViews::parse(&text) else {
        return FolderView::default();
    };
    saved.view(&key)
}

fn memory_view(app: &App, path: &Path) -> FolderView {
    let key = key_for_location(&Location::local(path)).expect("a folder key");
    views(app).view(&key)
}

fn seed_view(host: &mut Offscreen, path: &Path, view: FolderView) {
    let key = key_for_location(&Location::local(path)).expect("a folder key");
    host.runtime().update(move |app, tx| {
        change_sorts(
            app,
            |views| {
                views.update(&key, |entry| {
                    entry.sort = view.sort;
                    entry.icons_size = view.icons_size;
                })
            },
            tx,
        );
    });
    while host.turn() {}
}

fn flush_folder_views(host: &mut Offscreen) {
    host.runtime().update(|app, _| {
        let kept = app.window.folder_views_mut();
        kept.exiting = false;
        flush_at_exit(app);
        app.window.folder_views_mut().exiting = false;
    });
    while host.turn() {}
    strata_core::storage::writer::flush_at_exit();
    while host.turn() {}
}

type Case<'a> = (
    &'a str,
    &'a [(&'static str, Option<Tag>)],
    &'a [ItemStep],
    &'a [(&'static str, Option<Tag>)],
    u64,
);

const fn relocate_step(from: &'static str, to: &'static str) -> ItemStep {
    ItemStep::Relocate {
        from,
        to: Some(to),
        merged: false,
    }
}

const fn trash(root: &'static str) -> ItemStep {
    ItemStep::Forget {
        root,
        trashed: Some(TrashMount::KeepsNumbers),
    }
}

const fn trash_on(root: &'static str, mount: TrashMount) -> ItemStep {
    ItemStep::Forget {
        root,
        trashed: Some(mount),
    }
}

const fn relocation_cases() -> [Case<'static>; 15] {
    use ItemStep::{Forget, Relocate, ReplaceOnDisk, Restore, RestoreRenumbered};
    use Tag::{Blue, Green, Red};
    use TrashMount::{
        KeepsNumbers, RenewsNumbers, RenewsNumbersInOneBirthTick, RenewsNumbersWithoutBirths,
    };

    const SEEDED_DOCS: &[(&str, Option<Tag>)] = &[
        ("docs", Some(Red)),
        ("docs/inner", Some(Blue)),
        ("docs2", Some(Green)),
    ];
    const FORGOTTEN_DOCS: &[(&str, Option<Tag>)] =
        &[("docs", None), ("docs/inner", None), ("docs2", Some(Green))];

    [
        (
            "a rename carries the root and descendants but not a look-alike sibling",
            SEEDED_DOCS,
            &const { [relocate_step("docs", "notes")] },
            &[
                ("notes", Some(Red)),
                ("notes/inner", Some(Blue)),
                ("docs", None),
                ("docs/inner", None),
                ("docs2", Some(Green)),
            ],
            1,
        ),
        (
            "a move drops stale keys at and under its destination",
            &[
                ("docs", Some(Red)),
                ("dest/docs", Some(Green)),
                ("dest/docs/old", Some(Blue)),
            ],
            &const { [relocate_step("docs", "dest/docs")] },
            &[
                ("dest/docs", Some(Red)),
                ("dest/docs/old", None),
                ("docs", None),
            ],
            1,
        ),
        (
            "a merge keeps the destination root and carries descendants over it",
            &[
                ("docs", Some(Red)),
                ("docs/inner", Some(Blue)),
                ("dest/docs", Some(Green)),
                ("dest/docs/inner", Some(Red)),
            ],
            &[Relocate {
                from: "docs",
                to: Some("dest/docs"),
                merged: true,
            }],
            &[
                ("dest/docs", Some(Green)),
                ("dest/docs/inner", Some(Blue)),
                ("docs", None),
                ("docs/inner", None),
            ],
            1,
        ),
        (
            "a repeated relocation is a no-op",
            SEEDED_DOCS,
            &const {
                [
                    relocate_step("docs", "notes"),
                    relocate_step("docs", "notes"),
                ]
            },
            &[
                ("notes", Some(Red)),
                ("notes/inner", Some(Blue)),
                ("docs", None),
            ],
            1,
        ),
        (
            "a move off local storage drops the keys",
            SEEDED_DOCS,
            &[Relocate {
                from: "docs",
                to: None,
                merged: false,
            }],
            FORGOTTEN_DOCS,
            1,
        ),
        (
            "the trashed item restored at its path gets its keys back",
            SEEDED_DOCS,
            &const { [trash("docs"), Restore("docs")] },
            SEEDED_DOCS,
            2,
        ),
        (
            "another item restored at the trashed path gets nothing",
            SEEDED_DOCS,
            &const { [trash("docs"), ReplaceOnDisk("docs"), Restore("docs")] },
            FORGOTTEN_DOCS,
            1,
        ),
        (
            "a later trashed item with the same identity supersedes the kept keys",
            SEEDED_DOCS,
            &const { [trash("docs"), trash("docs"), Restore("docs")] },
            FORGOTTEN_DOCS,
            1,
        ),
        (
            "a permanent delete keeps nothing to restore",
            SEEDED_DOCS,
            &[
                Forget {
                    root: "docs",
                    trashed: None,
                },
                Restore("docs"),
            ],
            FORGOTTEN_DOCS,
            1,
        ),
        (
            "a trashed item its mount renumbered gets its keys back by its birth time",
            SEEDED_DOCS,
            &const { [trash_on("docs", RenewsNumbers), RestoreRenumbered("docs")] },
            SEEDED_DOCS,
            2,
        ),
        (
            "another number where numbers are kept is another item",
            SEEDED_DOCS,
            &const { [trash_on("docs", KeepsNumbers), RestoreRenumbered("docs")] },
            FORGOTTEN_DOCS,
            1,
        ),
        (
            "where only the number tells, the same number gets the keys back",
            SEEDED_DOCS,
            &const {
                [
                    trash_on("docs", RenewsNumbersWithoutBirths),
                    Restore("docs"),
                ]
            },
            SEEDED_DOCS,
            2,
        ),
        (
            "where only the number tells, another number gets nothing",
            SEEDED_DOCS,
            &const {
                [
                    trash_on("docs", RenewsNumbersWithoutBirths),
                    RestoreRenumbered("docs"),
                ]
            },
            FORGOTTEN_DOCS,
            1,
        ),
        (
            "a sibling sharing the trashed folder's birth tick keeps its keys apart",
            SEEDED_DOCS,
            &const {
                [
                    trash_on("docs", RenewsNumbersInOneBirthTick),
                    trash_on("docs2", RenewsNumbersInOneBirthTick),
                    Restore("docs"),
                ]
            },
            &[
                ("docs", Some(Red)),
                ("docs/inner", Some(Blue)),
                ("docs2", None),
            ],
            3,
        ),
        (
            "uncustomized items change nothing",
            &[("docs2", Some(Green))],
            &const {
                [
                    relocate_step("docs", "notes"),
                    trash("docs"),
                    Restore("docs"),
                ]
            },
            &[("docs2", Some(Green))],
            0,
        ),
    ]
}

fn run_step(host: &mut Offscreen, root: &Path, step: ItemStep, trashed_on: &mut TrashMount) {
    let path = |relative: &str| root.join(relative);
    let location = |relative: &str| Location::local(path(relative));
    match step {
        ItemStep::Relocate { from, to, merged } => {
            let from_loc = location(from);
            let to_loc = to.map_or_else(|| Location::uri("sftp://example.invalid/docs"), location);
            host.runtime().update(move |app, tx| {
                relocate(app, &from_loc, &to_loc, merged, tx);
            });
        }
        ItemStep::Forget {
            root: name,
            trashed,
        } => {
            *trashed_on = trashed.unwrap_or(*trashed_on);
            let id = trashed.map(|mount| synthetic_identity(&path(name), mount, false));
            let loc = location(name);
            host.runtime().update(move |app, tx| {
                forget_within(app, &loc, id, tx);
            });
        }
        ItemStep::Restore(name) | ItemStep::RestoreRenumbered(name) => {
            let renumbered = matches!(step, ItemStep::RestoreRenumbered(_));
            let restored = synthetic_identity(&path(name), *trashed_on, renumbered);
            let loc = location(name);
            host.runtime().update(move |app, tx| {
                restore(app, &loc, Some(restored), tx);
            });
        }
        ItemStep::ReplaceOnDisk(relative) => {
            fs::rename(path(relative), root.join("kept-alive")).expect("move original aside");
            fs::create_dir(path(relative)).expect("another folder");
        }
    }
    while host.turn() {}
}

#[test]
fn folder_views_follow_relocations_removals_and_restores() {
    hosted(
        MODULE,
        "folder_views_follow_relocations_removals_and_restores",
        |mut host| {
            for (case, seed, steps, expected, notified) in relocation_cases() {
                let root = tempfile::tempdir().expect("case root");
                fs::create_dir_all(root.path().join("docs")).expect("docs folder");
                for (relative, tag) in seed {
                    let dir = root.path().join(relative);
                    fs::create_dir_all(&dir).expect("folder");
                    seed_view(&mut host, &dir, view_for(*tag));
                }
                let before_sorts = sorts_revision(host.app());
                let before_rev = revision(host.app());
                let mut trashed_on = TrashMount::KeepsNumbers;

                for step in steps {
                    run_step(&mut host, root.path(), *step, &mut trashed_on);
                }

                assert_eq!(
                    (
                        sorts_revision(host.app()).wrapping_sub(before_sorts),
                        revision(host.app()).wrapping_sub(before_rev),
                    ),
                    (notified, notified),
                    "{case}: revision counts"
                );
                flush_folder_views(&mut host);
                for (relative, tag) in expected {
                    let dir = root.path().join(relative);
                    let want = view_for(*tag);
                    assert_eq!(
                        memory_view(host.app(), &dir),
                        want,
                        "{case}: memory {relative}"
                    );
                    assert_eq!(saved_view(&dir), want, "{case}: saved {relative}");
                }
            }
        },
    );
}

#[test]
fn folder_views_relocate_even_when_remember_folder_views_is_off() {
    hosted(
        MODULE,
        "folder_views_relocate_even_when_remember_folder_views_is_off",
        |mut host| {
            let root = tempfile::tempdir().expect("root");
            let from = root.path().join("alpha");
            let to = root.path().join("beta");
            fs::create_dir_all(&from).expect("alpha");
            let saved = view_for(Some(Tag::Red));
            seed_view(&mut host, &from, saved);

            host.runtime().update(|app, tx| {
                set_remember(app, false, tx);
            });
            while host.turn() {}

            let (from_loc, to_loc) = (Location::local(&from), Location::local(&to));
            host.runtime().update(move |app, tx| {
                relocate(app, &from_loc, &to_loc, false, tx);
            });
            while host.turn() {}

            assert_eq!(memory_view(host.app(), &from), FolderView::default());
            assert_eq!(memory_view(host.app(), &to), saved);
        },
    );
}

#[test]
fn a_folder_that_failed_to_open_forgets_its_settings_once_a_worker_proves_it_deleted() {
    hosted(
        MODULE,
        "a_folder_that_failed_to_open_forgets_its_settings_once_a_worker_proves_it_deleted",
        |mut host| {
            let root = tempfile::tempdir().expect("fixture");
            let crowded = root.path().join("crowded");
            let empty = root.path().join("empty");
            fs::create_dir_all(crowded.join("kept")).expect("fixture folder");
            fs::create_dir(&empty).expect("fixture folder");
            let saved = view_for(Some(Tag::Red));
            let paths = [
                crowded.join("gone"),
                crowded.join("kept"),
                empty.join("lost"),
            ];
            for path in &paths {
                seed_view(&mut host, path, saved);
            }

            let gate = Gate::default();
            let _scope = FsQuirks::install(
                root.path(),
                Quirks {
                    before: vec![(FsOp::Stat, "gone", 0, gate.racer())],
                    ..Quirks::default()
                },
            );
            let views_now =
                |host: &Offscreen| paths.each_ref().map(|path| memory_view(host.app(), path));

            for path in &paths {
                let loc = Location::local(path);
                host.runtime().update(move |app, _| {
                    forget_missing_folder(app, &loc);
                });
            }
            assert!(
                host.run_until(PATIENCE, |_| gate.reached()),
                "deletion check reached the worker seam"
            );
            assert_eq!(views_now(&host), [saved; 3], "kept until the check answers");

            gate.release();
            let forgotten = [FolderView::default(), saved, saved];
            assert!(
                host.run_until(PATIENCE, |h| views_now(h) == forgotten),
                "deleted folder forgotten once proved missing beside siblings"
            );
            let settle_until = std::time::Instant::now() + Duration::from_millis(200);
            while std::time::Instant::now() < settle_until {
                host.turn();
                std::thread::sleep(Duration::from_millis(10));
            }
            assert_eq!(
                views_now(&host),
                forgotten,
                "only the folder missing beside others is forgotten"
            );
            flush_folder_views(&mut host);
            assert_eq!(saved_view(&paths[0]), FolderView::default());
            assert_eq!(saved_view(&paths[1]), saved);
            assert_eq!(saved_view(&paths[2]), saved);
        },
    );
}

fn populate_sized_files(dir: &Path) {
    fs::create_dir_all(dir).expect("folder");
    for (name, size) in [("a.txt", 10), ("b.txt", 20), ("c.txt", 30)] {
        fs::write(dir.join(name), "x".repeat(size)).expect("file");
    }
}

fn entry_named(app: &App, name: &str) -> strata_core::model::FileEntry {
    let names = HashSet::from([name.to_owned()]);
    app.browser
        .entries_named(&names)
        .pop()
        .unwrap_or_else(|| panic!("missing entry {name}"))
}

fn wait_disk(host: &mut Offscreen, path: &Path, exists: bool) {
    assert!(
        host.run_until(PATIENCE, |_| path.exists() == exists),
        "{} expected exists={exists}",
        path.display()
    );
    while host.turn() {}
}

fn open_listed(host: &mut Offscreen, path: &Path, expected_len: usize) {
    host.app().open(Location::local(path));
    assert!(
        host.run_until(PATIENCE, |h| listed(h, 0).len() == expected_len),
        "folder {} did not list {expected_len} entries (got {:?})",
        path.display(),
        listed(host, 0)
    );
    while host.turn() {}
}

#[test]
fn rename_move_and_undo_carry_folder_sort_and_icons_size_end_to_end() {
    let size_down: SortOptions = (
        SortKey::Size,
        SortDirection::Descending,
        NameComparison::default(),
    );
    hosted(
        MODULE,
        "rename_move_and_undo_carry_folder_sort_and_icons_size_end_to_end",
        |mut host| {
            let root = tempfile::tempdir().expect("root");
            let alpha = root.path().join("alpha");
            let alpha_inner = alpha.join("inner");
            let beta = root.path().join("beta");
            let beta_inner = beta.join("inner");
            let dest = root.path().join("dest");
            let moved_beta = dest.join("beta");
            populate_sized_files(&alpha);
            fs::create_dir_all(&alpha_inner).expect("inner");
            fs::create_dir_all(&dest).expect("dest");

            let custom = FolderView {
                sort: Some(size_down),
                icons_size: Some(128),
            };
            let inner_view = view_for(Some(Tag::Blue));
            seed_view(&mut host, &alpha, custom);
            seed_view(&mut host, &alpha_inner, inner_view);

            // Rename alpha -> beta through Browser::rename.
            open_listed(&mut host, root.path(), 2);
            host.runtime().update(|app, _| {
                let target = entry_named(app, "alpha");
                app.browser.rename(target, "beta".to_owned());
            });
            wait_disk(&mut host, &beta, true);
            assert!(
                host.run_until(PATIENCE, |h| memory_view(h.app(), &beta) == custom
                    && memory_view(h.app(), &beta_inner) == inner_view
                    && memory_view(h.app(), &alpha) == FolderView::default()),
                "rename carries root and descendant folder views"
            );

            // Opening beta applies the relocated sort order and Icons thumbnail size live.
            host.runtime().update(|app, tx| {
                shell::show_view(app, "icons", tx);
            });
            while host.turn() {}
            open_listed(&mut host, &beta, 4);
            assert_eq!(listed(&host, 0), ["inner", "c.txt", "b.txt", "a.txt"]);
            assert_eq!(icons::size::shown(host.app()), 128);

            // Move beta -> dest/beta through Browser::place_entry.
            open_listed(&mut host, root.path(), 2);
            let parent_loc = Location::local(root.path());
            host.runtime().update(move |app, _| {
                let target = entry_named(app, "beta");
                let placed = TypedPath::parse("dest/beta", false, false).expect("path");
                app.browser
                    .place_entry(target, placed.within(&parent_loc), false);
            });
            wait_disk(&mut host, &moved_beta, true);
            assert!(
                host.run_until(PATIENCE, |h| memory_view(h.app(), &moved_beta) == custom
                    && memory_view(h.app(), &beta) == FolderView::default()),
                "move carries folder views to destination"
            );

            // Undo move returns folder views to beta; redo returns them to dest/beta.
            host.runtime().update(|app, tx| {
                run(app, "undo", On::Focus, tx);
            });
            wait_disk(&mut host, &beta, true);
            assert!(
                host.run_until(PATIENCE, |h| memory_view(h.app(), &beta) == custom
                    && memory_view(h.app(), &moved_beta) == FolderView::default()),
                "undo restores folder views to original path"
            );

            host.runtime().update(|app, tx| {
                run(app, "redo", On::Focus, tx);
            });
            wait_disk(&mut host, &moved_beta, true);
            assert!(
                host.run_until(PATIENCE, |h| memory_view(h.app(), &moved_beta) == custom
                    && memory_view(h.app(), &beta) == FolderView::default()),
                "redo moves folder views back to destination"
            );

            flush_folder_views(&mut host);
            assert_eq!(saved_view(&moved_beta), custom);
            assert_eq!(saved_view(&alpha), FolderView::default());
            assert_eq!(saved_view(&beta), FolderView::default());
        },
    );
}

#[test]
fn trash_and_undo_sync_folder_views_live_across_windows() {
    let size_down: SortOptions = (
        SortKey::Size,
        SortDirection::Descending,
        NameComparison::default(),
    );
    in_own_process(
        &format!("{MODULE}::trash_and_undo_sync_folder_views_live_across_windows"),
        &[],
        || {
            let ui = UiThread::claim().expect("UI thread");
            let mut first = Offscreen::new(ui, startup::load_settings());
            let mut second = Offscreen::new(ui, shell::share_settings(first.app()));

            let root = tempfile::tempdir().expect("root");
            let alpha = root.path().join("alpha");
            populate_sized_files(&alpha);
            let custom = FolderView {
                sort: Some(size_down),
                icons_size: Some(144),
            };
            seed_view(&mut first, &alpha, custom);
            let default_icons = shell::preferences(second.app()).icons_thumbnail_size;

            // Open alpha in second window in Icons mode to observe live sort & size updates.
            second.runtime().update(|app, tx| {
                shell::show_view(app, "icons", tx);
            });
            while second.turn() {}
            open_listed(&mut second, &alpha, 3);
            assert_eq!(listed(&second, 0), ["c.txt", "b.txt", "a.txt"]);
            assert_eq!(icons::size::shown(second.app()), 144);

            // Trash alpha from first window.
            open_listed(&mut first, root.path(), 1);
            first.runtime().update(|app, _| {
                let target = entry_named(app, "alpha");
                app.browser.delete(vec![target], false);
            });
            wait_disk(&mut first, &alpha, false);
            assert!(
                first.run_until(PATIENCE, |h| memory_view(h.app(), &alpha)
                    == FolderView::default()),
                "trashing drops saved folder views"
            );
            assert!(
                second.run_until(PATIENCE, |h| icons::size::shown(h.app()) == default_icons),
                "sibling window resets live Icons size when folder views are dropped"
            );

            // Undo trash from first window restores alpha's folder views live in both windows.
            first.runtime().update(|app, tx| {
                run(app, "undo", On::Focus, tx);
            });
            wait_disk(&mut first, &alpha, true);
            assert!(
                first.run_until(PATIENCE, |h| memory_view(h.app(), &alpha) == custom),
                "undoing trash restores folder views"
            );
            assert!(
                second.run_until(PATIENCE, |h| {
                    memory_view(h.app(), &alpha) == custom && icons::size::shown(h.app()) == 144
                }),
                "sibling window restores live Icons size after undo"
            );

            // Re-opening alpha confirms the restored sort order applies live.
            open_listed(&mut first, &alpha, 3);
            assert_eq!(listed(&first, 0), ["c.txt", "b.txt", "a.txt"]);
            flush_folder_views(&mut first);
            assert_eq!(saved_view(&alpha), custom);

            // Trashing in first window and restoring in second window shares the parked trash table.
            let id = synthetic_identity(&alpha, TrashMount::KeepsNumbers, false);
            let alpha_loc = Location::local(&alpha);
            first.runtime().update({
                let alpha_loc = alpha_loc.clone();
                move |app, tx| {
                    assert!(forget_within(app, &alpha_loc, Some(id), tx));
                }
            });
            assert!(
                first.run_until(PATIENCE, |h| listed(h, 0) == ["a.txt", "b.txt", "c.txt"]),
                "dropping folder views re-sorts open column in first window to default"
            );
            second.runtime().update(move |app, tx| {
                assert!(restore(app, &alpha_loc, Some(id), tx));
            });
            assert!(
                first.run_until(PATIENCE, |h| listed(h, 0) == ["c.txt", "b.txt", "a.txt"]),
                "restoring from sibling window re-applies custom sort live in first window"
            );
            assert!(
                second.run_until(PATIENCE, |h| icons::size::shown(h.app()) == 144),
                "restoring from sibling window re-applies custom Icons size live"
            );
        },
    );
}

#[test]
fn permanent_delete_drops_folder_views_and_opening_deleted_folder_prunes_via_load_failed() {
    hosted(
        MODULE,
        "permanent_delete_drops_folder_views_and_opening_deleted_folder_prunes_via_load_failed",
        |mut host| {
            let root = tempfile::tempdir().expect("root");
            let doomed = root.path().join("doomed");
            let doomed_child = doomed.join("sub");
            let vanished = root.path().join("vanished");
            let vanished_child = vanished.join("sub");
            let kept = root.path().join("kept");
            for dir in [&doomed_child, &vanished_child, &kept] {
                fs::create_dir_all(dir).expect("folder");
            }
            let saved = view_for(Some(Tag::Red));
            for dir in [&doomed, &doomed_child, &vanished, &vanished_child, &kept] {
                seed_view(&mut host, dir, saved);
            }

            // Permanent delete drops doomed and its descendant.
            open_listed(&mut host, root.path(), 3);
            host.runtime().update(|app, _| {
                let target = entry_named(app, "doomed");
                app.browser.delete_permanently(vec![target], false);
            });
            wait_disk(&mut host, &doomed, false);
            assert!(
                host.run_until(PATIENCE, |h| {
                    memory_view(h.app(), &doomed) == FolderView::default()
                        && memory_view(h.app(), &doomed_child) == FolderView::default()
                }),
                "permanent delete drops saved folder views for root and descendants"
            );

            // Delete `vanished` externally, then open it so Browser emits LoadFailed.
            fs::remove_dir_all(&vanished).expect("external delete");
            host.app().open(Location::local(&vanished));
            assert!(
                host.run_until(PATIENCE, |h| {
                    memory_view(h.app(), &vanished) == FolderView::default()
                        && memory_view(h.app(), &vanished_child) == FolderView::default()
                }),
                "LoadFailed on a deleted local folder prunes its saved views and descendants"
            );
            assert_eq!(memory_view(host.app(), &kept), saved);

            flush_folder_views(&mut host);
            assert_eq!(saved_view(&doomed), FolderView::default());
            assert_eq!(saved_view(&vanished), FolderView::default());
            assert_eq!(saved_view(&vanished_child), FolderView::default());
            assert_eq!(saved_view(&kept), saved);
        },
    );
}
