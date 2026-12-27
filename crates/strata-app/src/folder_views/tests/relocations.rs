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
enum Mount {
    Kept,
    Renewed,
    OneTick,
}
#[derive(Clone, Copy, Eq, PartialEq, Debug)]
enum Tag {
    R,
    B,
    G,
}

fn view_for(tag: Option<Tag>) -> FolderView {
    let (k, d, mode, sz, list) = match tag {
        Some(Tag::R) => (SortKey::Type, SortDirection::Ascending, "list", 128, 24),
        Some(Tag::B) => (SortKey::Modified, SortDirection::Ascending, "icons", 96, 32),
        Some(Tag::G) => (SortKey::Name, SortDirection::Descending, "columns", 160, 48),
        None => return FolderView::default(),
    };
    FolderView {
        sort: Some((k, d, NameComparison::default())),
        view_mode: Some(mode),
        icons_size: Some(sz),
        list_size: Some(list),
    }
}

fn synth_id(path: &Path, mount: Mount, renum: bool) -> ItemIdentity {
    let m = fs::symlink_metadata(path).expect("meta");
    let numbers = if matches!(mount, Mount::Kept) {
        InodeNumbers::Kept
    } else {
        InodeNumbers::Renewed
    };
    let born = if matches!(mount, Mount::OneTick) {
        1
    } else {
        m.ino() as i64
    };
    ItemIdentity {
        evidence: Evidence {
            device: m.dev(),
            inode: m.ino() + u64::from(renum),
            kind: FileType::Directory,
            birth: Some((born, 0)),
            handle: None,
            attributes: None,
        },
        traits: IdentityTraits {
            numbers,
            ..IdentityTraits::default()
        },
    }
}

fn mem_view(app: &App, path: &Path) -> FolderView {
    views(app).view(&key_for_location(&Location::local(path)).expect("key"))
}
fn act(host: &mut Offscreen, f: impl FnOnce(&mut App, &mut rune::Tx)) {
    host.runtime().update(f);
    while host.turn() {}
}
fn seed(host: &mut Offscreen, path: &Path, view: FolderView) {
    let key = key_for_location(&Location::local(path)).expect("key");
    act(host, move |a, tx| {
        change_sorts(
            a,
            |v| {
                v.update(&key, |e| {
                    *e = view;
                })
            },
            tx,
        );
    });
}
fn setup(host: &mut Offscreen, items: &[(&str, Option<Tag>)]) -> tempfile::TempDir {
    let root = tempfile::tempdir().expect("root");
    for &(rel, tag) in items {
        let d = root.path().join(rel);
        fs::create_dir_all(&d).expect("dir");
        seed(host, &d, view_for(tag));
    }
    root
}
fn check_views(
    host: &mut Offscreen,
    root: &Path,
    exp: &[(&str, Option<Tag>)],
    disk: bool,
    lbl: &str,
) {
    if disk {
        act(host, |a, _| {
            a.window.folder_views_mut().exiting = false;
            flush_at_exit(a);
            a.window.folder_views_mut().exiting = false;
        });
        strata_core::storage::writer::flush_at_exit();
        while host.turn() {}
    }
    let on_disk = disk.then(|| {
        FolderViews::parse(&fs::read_to_string(folder_views_path()).expect("toml"))
            .expect("p")
            .0
    });
    for &(rel, tag) in exp {
        let (d, want) = (root.join(rel), view_for(tag));
        assert_eq!(mem_view(host.app(), &d), want, "{lbl}: {rel}");
        if let Some(ref s) = on_disk {
            assert_eq!(
                s.view(&key_for_location(&Location::local(&d)).unwrap()),
                want,
                "{lbl}: disk {rel}"
            );
        }
    }
}
fn check_move(
    host: &mut Offscreen,
    lbl: &str,
    init: &[(&str, Option<Tag>)],
    to: Option<&str>,
    merged: bool,
    exp: &[(&str, Option<Tag>)],
    disk: bool,
) {
    let root = setup(host, init);
    let (s0, r0) = (sorts_revision(host.app()), revision(host.app()));
    let f = Location::local(root.path().join("docs"));
    let t = to.map_or_else(
        || Location::uri("sftp://x.invalid/docs"),
        |p| Location::local(root.path().join(p)),
    );
    act(host, move |a, tx| {
        relocate(a, &f, &t, merged, tx);
    });
    assert_eq!(
        (
            sorts_revision(host.app()).wrapping_sub(s0),
            revision(host.app()).wrapping_sub(r0)
        ),
        (1, 1),
        "{lbl}"
    );
    check_views(host, root.path(), exp, disk, lbl);
}
fn check_trash(
    host: &mut Offscreen,
    lbl: &str,
    mount: Mount,
    replace: bool,
    renum: bool,
    kept: bool,
) {
    let root = setup(
        host,
        &[
            ("docs", Some(Tag::R)),
            ("docs/in", Some(Tag::B)),
            ("docs2", Some(Tag::G)),
        ],
    );
    let (s0, r0) = (sorts_revision(host.app()), revision(host.app()));
    let d = root.path().join("docs");
    let (id, loc) = (synth_id(&d, mount, false), Location::local(&d));
    let l1 = loc.clone();
    act(host, move |a, tx| {
        forget_within(a, &l1, Some(id), tx);
    });
    if matches!(mount, Mount::OneTick) {
        let d2 = root.path().join("docs2");
        let (id2, l2) = (synth_id(&d2, mount, false), Location::local(&d2));
        act(host, move |a, tx| {
            forget_within(a, &l2, Some(id2), tx);
        });
    }
    if replace {
        fs::rename(&d, root.path().join("kept")).expect("mv");
        fs::create_dir(&d).expect("mkdir");
    }
    let rid = synth_id(&d, mount, renum);
    act(host, move |a, tx| {
        restore(a, &loc, Some(rid), tx);
    });
    let notif = 1 + u64::from(kept) + u64::from(matches!(mount, Mount::OneTick));
    assert_eq!(
        (
            sorts_revision(host.app()).wrapping_sub(s0),
            revision(host.app()).wrapping_sub(r0)
        ),
        (notif, notif),
        "{lbl}"
    );
    let d2_tag = (!matches!(mount, Mount::OneTick)).then_some(Tag::G);
    let exp = if kept {
        [
            ("docs", Some(Tag::R)),
            ("docs/in", Some(Tag::B)),
            ("docs2", d2_tag),
        ]
    } else {
        [("docs", None), ("docs/in", None), ("docs2", d2_tag)]
    };
    check_views(host, root.path(), &exp, lbl == "trash+restore", lbl);
}

#[test]
fn relocation_matrix_remember_off_and_worker_pruning() {
    use Tag::{B, G, R};
    let s = [("docs", Some(R)), ("docs/in", Some(B)), ("docs2", Some(G))];
    hosted(
        MODULE,
        "relocation_matrix_remember_off_and_worker_pruning",
        |mut host| {
            for (lbl, init, to, merged, exp, disk) in [
                (
                    "rename",
                    &s[..],
                    Some("notes"),
                    false,
                    &[
                        ("notes", Some(R)),
                        ("notes/in", Some(B)),
                        ("docs", None),
                        ("docs2", Some(G)),
                    ][..],
                    true,
                ),
                (
                    "move stale",
                    &[
                        ("docs", Some(R)),
                        ("d/docs", Some(G)),
                        ("d/docs/old", Some(B)),
                    ],
                    Some("d/docs"),
                    false,
                    &[("d/docs", Some(R)), ("d/docs/old", None), ("docs", None)],
                    false,
                ),
                (
                    "replace with default views",
                    &[("docs", None), ("d/docs", Some(G)), ("d/docs/old", Some(B))],
                    Some("d/docs"),
                    false,
                    &[("d/docs", None), ("d/docs/old", None)],
                    true,
                ),
                (
                    "merge",
                    &[
                        ("docs", Some(R)),
                        ("docs/in", Some(B)),
                        ("d/docs", Some(G)),
                        ("d/docs/in", Some(R)),
                    ],
                    Some("d/docs"),
                    true,
                    &[("d/docs", Some(G)), ("d/docs/in", Some(B)), ("docs", None)],
                    false,
                ),
                (
                    "off local",
                    &s,
                    None,
                    false,
                    &[("docs", None), ("docs/in", None), ("docs2", Some(G))],
                    false,
                ),
            ] {
                check_move(&mut host, lbl, init, to, merged, exp, disk);
            }
            for (lbl, m, rep, ren, kept) in [
                ("trash+restore", Mount::Kept, false, false, true),
                ("replaced", Mount::Kept, true, false, false),
                ("renum birth", Mount::Renewed, false, true, true),
                ("kept rejects", Mount::Kept, false, true, false),
                ("shared tick", Mount::OneTick, false, false, true),
            ] {
                check_trash(&mut host, lbl, m, rep, ren, kept);
            }

            // Relocate with remember_folder_views = false + worker stat-gate pruning.
            let root = tempfile::tempdir().expect("root");
            let (from, to) = (root.path().join("alpha"), root.path().join("beta"));
            fs::create_dir_all(&from).expect("alpha");
            let red = view_for(Some(R));
            seed(&mut host, &from, red);
            act(&mut host, |a, tx| set_remember(a, false, tx));
            let (fl, tl) = (Location::local(&from), Location::local(&to));
            act(&mut host, move |a, tx| {
                relocate(a, &fl, &tl, false, tx);
            });
            assert_eq!(
                (mem_view(host.app(), &from), mem_view(host.app(), &to)),
                (FolderView::default(), red)
            );
            act(&mut host, |a, tx| set_remember(a, true, tx));

            let fix = tempfile::tempdir().expect("fix");
            let (crowded, empty) = (fix.path().join("crowded"), fix.path().join("empty"));
            fs::create_dir_all(crowded.join("kept")).expect("kept");
            fs::create_dir(&empty).expect("empty");
            let paths = [
                crowded.join("gone"),
                crowded.join("kept"),
                empty.join("lost"),
            ];
            for p in &paths {
                seed(&mut host, p, red);
            }
            let gate = Gate::default();
            let _scope = FsQuirks::install(
                fix.path(),
                Quirks {
                    before: vec![(FsOp::Stat, "gone", 0, gate.racer())],
                    ..Quirks::default()
                },
            );
            let now = |h: &Offscreen| paths.each_ref().map(|p| mem_view(h.app(), p));
            for p in &paths {
                let loc = Location::local(p);
                host.runtime()
                    .update(move |a, _| forget_missing_folder(a, &loc));
            }
            assert!(host.run_until(PATIENCE, |_| gate.reached()) && now(&host) == [red; 3]);
            gate.release();
            let want = [FolderView::default(), red, red];
            assert!(host.run_until(PATIENCE, |h| now(h) == want));
            host.run_until(Duration::from_millis(120), |_| false);
            assert_eq!(now(&host), want);
        },
    );
}

#[test]
fn end_to_end_rename_move_undo_redo_delete_load_failed_and_cross_window_trash() {
    let size_down: SortOptions = (
        SortKey::Size,
        SortDirection::Descending,
        NameComparison::default(),
    );
    in_own_process(
        &format!(
            "{MODULE}::end_to_end_rename_move_undo_redo_delete_load_failed_and_cross_window_trash"
        ),
        &[],
        || {
            let ui = UiThread::claim().expect("ui");
            let mut first = Offscreen::new(ui, startup::load_settings());
            let mut second = Offscreen::new(ui, shell::share_settings(first.app()));
            let entry = |a: &App, name: &str| {
                a.browser
                    .entries_named(&HashSet::from([name.to_owned()]))
                    .pop()
                    .expect("e")
            };
            let open_n = |h: &mut Offscreen, p: &Path, n: usize| {
                h.app().open(Location::local(p));
                assert!(h.run_until(PATIENCE, |h| listed(h, 0).len() == n));
                while h.turn() {}
            };

            let root = tempfile::tempdir().expect("root");
            let (alpha, beta, dest) = (
                root.path().join("alpha"),
                root.path().join("beta"),
                root.path().join("dest"),
            );
            let (alpha_in, beta_in, moved) = (alpha.join("in"), beta.join("in"), dest.join("beta"));
            fs::create_dir_all(&alpha_in).expect("in");
            fs::create_dir_all(&dest).expect("dest");
            for (n, sz) in [("a.txt", 10), ("c.txt", 30)] {
                fs::write(alpha.join(n), "x".repeat(sz)).expect("w");
            }
            let custom = FolderView {
                sort: Some(size_down),
                view_mode: None,
                icons_size: Some(128),
                list_size: Some(40),
            };
            let inner_v = view_for(Some(Tag::B));
            seed(&mut first, &alpha, custom);
            seed(&mut first, &alpha_in, inner_v);

            open_n(&mut first, root.path(), 2);
            first.runtime().update(move |a, _| {
                a.browser.rename(entry(a, "alpha"), "beta".into());
            });
            assert!(first.run_until(PATIENCE, |h| beta.exists()
                && mem_view(h.app(), &beta) == custom
                && mem_view(h.app(), &beta_in) == inner_v));
            first.runtime().update(|a, tx| {
                shell::show_view(a, "icons", tx);
            });
            open_n(&mut first, &beta, 3);
            assert_eq!(
                (listed(&first, 0), icons::size::shown(first.app())),
                (vec!["in".into(), "c.txt".into(), "a.txt".into()], 128)
            );

            open_n(&mut first, root.path(), 2);
            let pl = Location::local(root.path());
            first.runtime().update(move |a, _| {
                let placed = TypedPath::parse("dest/beta", false, false).expect("p");
                a.browser
                    .place_entry(entry(a, "beta"), placed.within(&pl), false);
            });
            assert!(first.run_until(PATIENCE, |h| moved.exists()
                && mem_view(h.app(), &moved) == custom));
            first.runtime().update(|a, tx| {
                run(a, "undo", On::Focus, tx);
            });
            assert!(first.run_until(PATIENCE, |h| beta.exists()
                && mem_view(h.app(), &beta) == custom
                && mem_view(h.app(), &moved) == FolderView::default()));
            while first.turn() {}
            first.runtime().update(|a, tx| {
                run(a, "redo", On::Focus, tx);
            });
            assert!(first.run_until(PATIENCE, |h| moved.exists()
                && mem_view(h.app(), &moved) == custom));

            let (doomed, vanished) = (root.path().join("doomed"), root.path().join("vanished"));
            fs::create_dir_all(doomed.join("sub")).expect("dir");
            fs::create_dir(&vanished).expect("dir");
            for d in [&doomed, &doomed.join("sub"), &vanished] {
                seed(&mut first, d, custom);
            }
            open_n(&mut first, root.path(), 3);
            first.runtime().update(move |a, _| {
                a.browser
                    .delete_permanently(vec![entry(a, "doomed")], false)
            });
            assert!(first.run_until(PATIENCE, |h| !doomed.exists()
                && mem_view(h.app(), &doomed) == FolderView::default()
                && mem_view(h.app(), &doomed.join("sub")) == FolderView::default()));
            fs::remove_dir(&vanished).expect("rm");
            first.app().open(Location::local(&vanished));
            assert!(first.run_until(PATIENCE, |h| mem_view(h.app(), &vanished)
                == FolderView::default()));

            let wroot = tempfile::tempdir().expect("wroot");
            let wdir = wroot.path().join("wdir");
            fs::create_dir(&wdir).expect("dir");
            fs::write(wdir.join("a.txt"), "x").expect("w");
            let wcustom = FolderView {
                sort: Some(size_down),
                view_mode: None,
                icons_size: Some(144),
                list_size: None,
            };
            seed(&mut first, &wdir, wcustom);
            let def_icons = shell::preferences(second.app()).icons_thumbnail_size;
            second.runtime().update(|a, tx| {
                shell::show_view(a, "icons", tx);
            });
            open_n(&mut second, &wdir, 1);
            assert_eq!(icons::size::shown(second.app()), 144);
            open_n(&mut first, wroot.path(), 1);
            first
                .runtime()
                .update(move |a, _| a.browser.delete(vec![entry(a, "wdir")], false));
            assert!(first.run_until(PATIENCE, |h| !wdir.exists()
                && mem_view(h.app(), &wdir) == FolderView::default()));
            assert!(second.run_until(PATIENCE, |h| icons::size::shown(h.app()) == def_icons));
            first.runtime().update(|a, tx| {
                run(a, "undo", On::Focus, tx);
            });
            assert!(first.run_until(PATIENCE, |h| wdir.exists()
                && mem_view(h.app(), &wdir) == wcustom));
            assert!(second.run_until(PATIENCE, |h| icons::size::shown(h.app()) == 144));
        },
    );
}
