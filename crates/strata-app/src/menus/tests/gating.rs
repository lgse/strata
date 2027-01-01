// SPDX-License-Identifier: MIT

use std::{cell::RefCell, rc::Rc};

use strata_components::{context_menu::MenuIcon, contract::Rect};
use strata_core::model::{EntryKind, FileEntry, Location, MetadataValue};
use strata_kit::icons::IconName;

use super::{
    ChooserEntryTarget, EntryTarget, FolderTarget, Hints, chooser_entry, click_menu_label,
    directory, entry, file, folder, hint, item_of, items, labels, of, one, sections, send_esc,
    trash_entry,
};
use crate::{
    App, commands, shell,
    test_support::{PATIENCE, hosted_with_source, remote::RemoteFileSource},
};

const FILT: u8 = 1;
const NO_CREATE: u8 = 2;
const NO_TRASH_DEL: u8 = 4;

fn uri_entry(uri: &str, name: &str, kind: EntryKind) -> FileEntry {
    FileEntry {
        location: Location::uri(uri),
        kind,
        ..file(name)
    }
}
fn folder_at(location: &Location) -> FolderTarget<'_> {
    FolderTarget {
        location,
        has_entries: true,
        can_create: true,
        can_paste: true,
        can_paste_symlink: true,
        can_open_terminal: crate::terminal::can_open(location),
        hidden_shown: false,
        administrator_access: true,
        typing: Hints::default_map(true),
    }
}
fn recent_file(path: &std::path::Path, name: &str, recent_uri: Option<&str>) -> FileEntry {
    FileEntry {
        location: Location::local(path),
        native_name: name.into(),
        display_name: name.into(),
        recent_uri: recent_uri.map(str::to_owned),
        ..file(name)
    }
}
fn tgt(
    e: &FileEntry,
    es: &[FileEntry],
    dir: Option<&'static Location>,
    flags: u8,
) -> EntryTarget<'static> {
    let base = of(e, es, true);
    EntryTarget {
        folder: dir.or(base.folder),
        filtering: flags & FILT != 0,
        can_create: flags & NO_CREATE == 0,
        can_trash: (flags & NO_TRASH_DEL != 0).then_some(false),
        can_delete: (flags & NO_TRASH_DEL != 0).then_some(true),
        ..base
    }
}
fn check(lbls: &[String], shows: &str, hides: &str) {
    for ok in shows.split('|').filter(|s| !s.is_empty()) {
        assert!(lbls.iter().any(|l| l == ok), "must show {ok}: {lbls:?}");
    }
    for bad in hides.split('|').filter(|s| !s.is_empty()) {
        assert!(!lbls.iter().any(|l| l == bad), "must hide {bad}: {lbls:?}");
    }
}

#[test]
fn location_chooser_preview_open_location_and_recent_gating() {
    let top_exec = FileEntry {
        mode: MetadataValue::Known(0o755),
        ..trash_entry("trash:///run.sh", "run.sh", EntryKind::File)
    };
    let (nested_f, nested_d) = (
        trash_entry("trash:///folder/c.txt", "c.txt", EntryKind::File),
        trash_entry("trash:///folder/sub", "sub", EntryKind::Directory),
    );
    let (hosts, rem_a) = (
        uri_entry("admin:///etc/hosts", "hosts", EntryKind::File),
        uri_entry("sftp://s/share/a.txt", "a.txt", EntryKind::File),
    );
    let (la, lb) = (file("a.txt"), file("b.txt"));
    let (mt, mr) = ([top_exec.clone(), nested_d], [la.clone(), rem_a.clone()]);
    let s = std::slice::from_ref;

    let (tm, am, rm) = (
        entry(&tgt(&top_exec, s(&top_exec), None, NO_CREATE)),
        entry(&one(&hosts, true)),
        entry(&tgt(&rem_a, s(&rem_a), None, NO_TRASH_DEL)),
    );
    assert!(
        item_of(&tm, "Permanently delete").danger
            && hint(&tm, "Permanently delete") == Some("Delete")
            && hint(&am, "Permanently delete") == Some("Shift+Delete")
            && item_of(&rm, "Delete without Trash").danger
    );

    for (m, shows, hides) in [
        (
            tm,
            "Restore|Cut|Move to…|Permanently delete",
            "New Folder|Rename|Compress…|Customize…|Run|Pin to sidebar|Open file location|Move to Trash|Delete without Trash",
        ),
        (
            entry(&tgt(&nested_f, s(&nested_f), None, NO_CREATE)),
            "Copy|Copy to…",
            "New Folder|Cut|Rename|Move to…|Compress…|Customize…|Restore|Move to Trash|Permanently delete",
        ),
        (
            entry(&of(&mt[0], &mt, true)),
            "",
            "New Folder with Selection|Cut|Move to…|Compress…|Restore items|Move to Trash|Permanently delete",
        ),
        (
            am,
            "Permanently delete",
            "Open With…|Compress…|Customize…|Move to Trash|Delete without Trash",
        ),
        (
            rm,
            "Delete without Trash",
            "Compress…|Customize…|Move to Trash|Permanently delete",
        ),
        (
            entry(&tgt(&mr[0], &mr, None, NO_TRASH_DEL)),
            "Permanently delete",
            "Compress…|Delete without Trash",
        ),
        (entry(&one(&file("r.pdf"), true)), "Quick preview", ""),
        (
            entry(&one(
                &uri_entry("sftp://s/r.pdf", "r.pdf", EntryKind::File),
                true,
            )),
            "",
            "Quick preview",
        ),
        (entry(&one(&file("setup.exe"), true)), "Quick preview", ""),
        (
            entry(&one(
                &uri_entry("sftp://s/setup.exe", "setup.exe", EntryKind::File),
                true,
            )),
            "",
            "Quick preview",
        ),
    ] {
        check(&labels(&m), shows, hides);
    }

    assert_eq!(
        sections(&folder(&folder_at(&Location::uri("trash:///")))),
        [
            vec!["Select All", "Refresh", "Show Hidden Files"],
            vec!["Properties"]
        ]
    );
    assert_eq!(
        sections(&folder(&folder_at(&Location::uri("recent:///")))),
        [vec!["Select All", "Refresh", "Show Hidden Files"]]
    );
    let (abg, rbg, sbg) = (
        folder(&folder_at(&Location::uri("admin:///etc"))),
        folder(&folder_at(&Location::uri("sftp://s/share"))),
        folder(&folder_at(&Location::uri("smb://s/share"))),
    );
    assert_eq!(
        [&abg, &rbg, &sbg].map(|menu| item_of(menu, "Open in Terminal").enabled),
        [false, true, false]
    );
    assert_eq!(
        (&sections(&abg)[1][..], &sections(&rbg)[1][..]),
        (
            &["Open in Terminal", "Open in New Tab"][..],
            &["Open With…", "Open in Terminal", "Open in New Tab"][..]
        )
    );

    let ch = |e: &FileEntry, es: &[FileEntry], it, ct, cd| {
        chooser_entry(&ChooserEntryTarget {
            entry: e,
            entries: es,
            in_trash: it,
            can_trash: ct,
            can_delete: cd,
            typing: Hints::default_map(true),
        })
    };
    let tt = trash_entry("trash:///note.txt", "note.txt", EntryKind::File);
    assert_eq!(
        labels(&ch(&tt, s(&tt), true, Some(false), Some(false))),
        ["Quick preview", "Properties", "Permanently delete"]
    );
    assert_eq!(
        labels(&ch(&nested_f, s(&nested_f), true, Some(false), Some(false))),
        ["Quick preview", "Properties"]
    );
    assert_eq!(
        labels(&ch(&rem_a, s(&rem_a), false, Some(false), Some(true))),
        [
            "Rename",
            "Quick preview",
            "Properties",
            "Delete without Trash"
        ]
    );
    assert_eq!(
        labels(&ch(&la, &mr, false, Some(false), Some(true))),
        ["Rename", "Properties", "Permanently delete"]
    );
    check(
        &labels(&ch(&la, &[la.clone(), lb], false, None, None)),
        "Compress…",
        "",
    );

    let (local, sub_f) = (
        file("note-b.md"),
        FileEntry {
            location: Location::local("/tmp/menus/alpha/note-b.md"),
            ..file("note-b.md")
        },
    );
    let root: &'static Location = Box::leak(Box::new(Location::local("/tmp/menus")));
    let recent: &'static Location = Box::leak(Box::new(Location::uri("recent:///")));
    for (t, exp) in [
        (one(&local, true), false),
        (tgt(&local, s(&local), None, FILT), true),
        (tgt(&sub_f, s(&sub_f), Some(root), 0), true),
        (tgt(&local, s(&local), Some(recent), NO_CREATE), true),
        (
            tgt(&directory("alpha"), s(&directory("alpha")), None, FILT),
            false,
        ),
        (tgt(&tt, s(&tt), None, FILT), false),
    ] {
        assert_eq!(
            labels(&entry(&t)).iter().any(|l| l == "Open file location"),
            exp
        );
    }

    let (ra, rb, no_uri) = (
        FileEntry {
            recent_uri: Some("recent:///alpha".into()),
            ..file("alpha.zip")
        },
        FileEntry {
            recent_uri: Some("recent:///beta".into()),
            ..file("beta.txt")
        },
        file("gamma.txt"),
    );
    let sr = entry(&tgt(&ra, s(&ra), Some(recent), NO_CREATE));
    assert!(
        &*item_of(&sr, "Remove from Recent").action == "remove-from-recent"
            && item_of(&sr, "Remove from Recent").icon == Some(MenuIcon::Named(IconName::Recent))
    );
    check(
        &labels(&entry(&tgt(
            &ra,
            &[ra.clone(), rb],
            Some(recent),
            NO_CREATE,
        ))),
        "Remove from Recent",
        "",
    );
    for t in [
        tgt(&no_uri, s(&no_uri), Some(recent), NO_CREATE),
        tgt(&ra, &[ra.clone(), no_uri], Some(recent), NO_CREATE),
        tgt(&ra, s(&ra), Some(root), 0),
    ] {
        check(&labels(&entry(&t)), "", "Remove from Recent");
    }
    check(
        &labels(&ch(&ra, s(&ra), false, None, None)),
        "",
        "Remove from Recent",
    );
}

#[test]
fn recent_removal_and_chooser_trash_restore_gating() {
    let disk = tempfile::tempdir().unwrap();
    let (alpha, beta, gamma) = (
        disk.path().join("alpha.txt"),
        disk.path().join("beta.txt"),
        disk.path().join("gamma.txt"),
    );
    for p in [&alpha, &beta, &gamma] {
        std::fs::write(p, "keep").unwrap();
    }
    let entries = vec![
        recent_file(&alpha, "alpha.txt", Some("recent:///alpha")),
        recent_file(&beta, "beta.txt", Some("recent:///beta")),
        recent_file(&gamma, "gamma.txt", Some("recent:///gamma")),
    ];
    let trashed = trash_entry("trash:///note.txt", "note.txt", EntryKind::File);
    let source = RemoteFileSource::new();
    for uri in ["recent:///", "trash:///", "sftp://server/share"] {
        source.mark_mounted(uri);
    }
    source.set_listing("recent:///", entries.clone());
    source.set_listing("trash:///", vec![trashed.clone()]);
    source.set_listing(
        "sftp://server/share",
        vec![recent_file(&alpha, "alpha.txt", Some("recent:///alpha"))],
    );
    let fs_src = source.clone();

    hosted_with_source(
        "menus::tests::gating",
        "recent_removal_and_chooser_trash_restore_gating",
        move || Rc::new(fs_src),
        move |mut host| {
            let open_row_menu = |h: &mut crate::host::offscreen::Offscreen, loc: &Location| {
                let t = loc.clone();
                h.runtime().update(move |app, tx| {
                    crate::menus::open(
                        app,
                        crate::menus::Request {
                            depth: 0,
                            entry: Some(shell::id_of(app, &t)),
                            anchor: Rect::new(40.0, 40.0, 0.0, 0.0),
                        },
                        tx,
                    )
                });
                while h.turn() {}
            };
            let open_uri = |h: &mut crate::host::offscreen::Offscreen, uri: &str, count: usize| {
                let loc = Location::uri(uri);
                h.app().open(loc.clone());
                assert!(h.run_until(PATIENCE, |h| {
                    h.app().browser().active_location().as_ref() == Some(&loc)
                        && h.app()
                            .browser()
                            .column_entry_counts(0)
                            .is_some_and(|c| c.total == count)
                }));
                while h.turn() {}
            };

            open_uri(&mut host, "trash:///", 1);
            for (chooser, shows, hides) in
                [(true, "", "Restore|Restore items"), (false, "Restore", "")]
            {
                host.app().browser().set_chooser_mode(chooser);
                open_row_menu(&mut host, &trashed.location);
                let lbls: Vec<_> = items(host.app().menu.state.model().unwrap())
                    .map(|i| i.label.clone())
                    .collect();
                check(&lbls, shows, hides);
                send_esc(&mut host);
            }

            let (removed, remaining) = (
                Rc::new(RefCell::new(Vec::<String>::new())),
                Rc::new(RefCell::new(entries)),
            );
            let (sink, src_d, rem_d) = (Rc::clone(&removed), source.clone(), Rc::clone(&remaining));
            shell::recent_removal(host.app()).set_test_handler(move |uri| {
                sink.borrow_mut().push(uri.into());
                rem_d
                    .borrow_mut()
                    .retain(|e| e.recent_uri.as_deref() != Some(uri));
                src_d.set_listing("recent:///", rem_d.borrow().clone());
                Ok(())
            });
            open_uri(&mut host, "recent:///", 3);
            host.runtime().update(|app, tx| {
                commands::run(app, "select-all", commands::On::Column(0), tx);
            });
            while host.turn() {}
            open_row_menu(&mut host, &Location::local(&alpha));
            click_menu_label(&mut host, "Remove from Recent");
            assert!(host.run_until(PATIENCE, |_| removed.borrow().len() == 3));
            let mut got = removed.borrow().clone();
            got.sort();
            assert!(
                got == ["recent:///alpha", "recent:///beta", "recent:///gamma"]
                    && [&alpha, &beta, &gamma].iter().all(|p| p.exists())
            );

            open_uri(&mut host, "sftp://server/share", 1);
            let mut out = None;
            let loc = Location::local(&alpha);
            host.runtime().update(|app: &mut App, tx| {
                out = Some(commands::run(
                    app,
                    "remove-from-recent",
                    commands::On::Row((0, shell::id_of(app, &loc))),
                    tx,
                ));
            });
            while host.turn() {}
            assert_eq!(
                (out, removed.borrow().len()),
                (Some(commands::Outcome::Declined), 3)
            );
        },
    );
}

#[test]
fn open_as_administrator_needs_admin_support_and_a_native_non_admin_location() {
    let native = Location::local("/tmp/menus");
    let shows = |location: &Location, access: bool| {
        let target = FolderTarget {
            administrator_access: access,
            ..folder_at(location)
        };
        labels(&folder(&target))
            .iter()
            .any(|label| label == "Open as Administrator")
    };

    assert!(shows(&native, true));
    for (location, access) in [
        (native, false),
        (Location::uri("admin:///tmp/menus"), true),
        (Location::uri("sftp://server/share"), true),
    ] {
        assert!(!shows(&location, access), "{location:?}");
    }
}

#[test]
fn open_as_administrator_row_navigates_to_admin_scheme() {
    let folder = tempfile::tempdir().unwrap();
    let location = Location::local(folder.path());
    let administrator = location.as_administrator().unwrap();
    let source = RemoteFileSource::new();
    source.mark_mounted(administrator.uri_value().unwrap());
    let files = source.clone();

    hosted_with_source(
        "menus::tests::gating",
        "open_as_administrator_row_navigates_to_admin_scheme",
        move || Rc::new(files),
        move |mut host| {
            host.app().open(location.clone());
            assert!(host.run_until(PATIENCE, |h| {
                h.app().browser().active_location().as_ref() == Some(&location)
            }));
            while host.turn() {}
            host.runtime().update(|app, tx| {
                assert_eq!(
                    commands::run(app, "open-as-administrator", commands::On::Column(0), tx),
                    commands::Outcome::Ran
                );
            });
            assert!(host.run_until(PATIENCE, |h| {
                h.app().browser().active_location().as_ref() == Some(&administrator)
            }));
            while host.turn() {}
        },
    );
}
