// SPDX-License-Identifier: MIT

use std::os::unix::fs::PermissionsExt;

use rune::{Key, Mods};
use strata_components::{collection::selection::Position, contract::EntryId};
use strata_core::model::Location;

use super::SinglePane;
use crate::{
    host::offscreen::Offscreen,
    test_support::{
        PATIENCE, fixture,
        view::{
            Shape, assert_browser_agrees, browser_holds, choose, double_click, drawn, field,
            hosted_in, idle, open, press, right_click, right_click_blank, seen, shift, wait, wheel,
        },
    },
};

const MODULE: &str = "single::tests";
const FIXTURE: [&str; 5] = ["archive", "documents", "pictures", "readme.md", "todo.txt"];

const ICONS: Shape = Shape {
    described: "Icons view",
    list: "grid",
    entry: "grid-cell",
};
const LIST: Shape = Shape {
    described: "List view",
    list: "list",
    entry: "list-item",
};

fn listed<V: SinglePane>(host: &mut Offscreen, name: &str) {
    assert!(host.run_until(PATIENCE, |h| {
        let p = &V::single(h.app()).pane;
        p.listing().is_some_and(|l| l.title() == name)
            && p.load() == Some(&crate::listing::Load::Listed)
    }));
    idle(host);
}

fn cursor<V: SinglePane>(host: &Offscreen) -> Option<EntryId> {
    V::single(host.app()).pane.collection().selection.cursor()
}

#[test]
fn list_explorer_mode_full_single_pane_lifecycle() {
    hosted_in(
        MODULE,
        "explorer",
        "list_explorer_mode_full_single_pane_lifecycle",
        |mut host| {
            let folder = fixture();
            let title = Location::local(folder.path()).display_name();
            let first = open(&mut host, LIST, folder.path());
            assert_eq!(first.pane, Some([title.clone(), LIST.described.to_owned()]));
            assert_eq!(first.names(), FIXTURE);
            assert_eq!(
                first
                    .entries
                    .iter()
                    .map(|[_, k]| k.as_str())
                    .collect::<Vec<_>>(),
                ["Folder", "Folder", "Folder", "File", "File"]
            );
            assert_eq!(first.focused.as_deref(), Some("archive"));
            assert_browser_agrees(&host, LIST, "launch");

            // 1) Keyboard nav + Shift range selection stay synced with browser.
            press(&mut host, Key::End, Mods::default());
            press(&mut host, Key::Up, Mods::default());
            for (k, m, foc, sel) in [
                (Key::Down, Mods::default(), "todo.txt", &["todo.txt"][..]),
                (Key::Up, Mods::default(), "readme.md", &["readme.md"]),
                (Key::Down, shift(), "todo.txt", &["readme.md", "todo.txt"]),
                (Key::Up, shift(), "readme.md", &["readme.md"]),
            ] {
                press(&mut host, k, m);
                let s = seen(&host, LIST);
                assert_eq!(
                    (
                        s.focused.as_deref(),
                        s.selected.iter().map(String::as_str).collect::<Vec<_>>()
                    ),
                    (Some(foc), sel.to_vec())
                );
                assert_browser_agrees(&host, LIST, foc);
            }

            // 2) F2 rename + Tab/Shift+Tab advance and end cleanly.
            press(&mut host, Key::Function(2), Mods::default());
            assert!(host.run_until(PATIENCE, |h| field(h) == Some(("readme.md".into(), true))));
            for (mods, exp) in [(Mods::default(), "todo.txt"), (shift(), "readme.md")] {
                press(&mut host, Key::Tab, mods);
                assert!(
                    host.run_until(PATIENCE, |h| field(h) == Some((exp.into(), true)))
                        && browser_holds(&host).0 == [exp]
                );
            }
            press(&mut host, Key::Tab, Mods::default());
            press(&mut host, Key::Tab, Mods::default());
            assert!(host.run_until(PATIENCE, |h| field(h).is_none()));
            assert!(
                seen(&host, LIST).focused.as_deref() == Some("todo.txt")
                    && browser_holds(&host).0 == ["todo.txt"]
            );

            // 3) Right-click selection, multi-selection retention, blank menu, and menu Rename.
            assert_eq!(
                right_click(&mut host, LIST, "readme.md").as_deref(),
                Some("readme.md")
            );
            assert_eq!(
                browser_holds(&host),
                (vec!["readme.md".into()], Some("readme.md".into()))
            );
            press(&mut host, Key::Escape, Mods::default());
            press(&mut host, Key::Home, Mods::default());
            press(&mut host, Key::Down, shift());
            assert_eq!(
                right_click(&mut host, LIST, "documents").as_deref(),
                Some("documents")
            );
            assert_eq!(browser_holds(&host).0, ["archive", "documents"]);
            press(&mut host, Key::Escape, Mods::default());
            assert_eq!(right_click_blank(&mut host, LIST), Some(title));
            press(&mut host, Key::Escape, Mods::default());
            right_click(&mut host, LIST, "readme.md");
            choose(&mut host, "Rename");
            assert!(host.run_until(PATIENCE, |h| field(h) == Some(("readme.md".into(), true))));
            press(&mut host, Key::Escape, Mods::default());

            // 4) Double-click opens folder in place with single column and first-row cursor.
            double_click(&mut host, LIST, "documents");
            let dc = wait(&mut host, LIST, "dc", |s| {
                s.pane.as_ref().is_some_and(|[n, _]| n == "documents") && s.focused.is_some()
            });
            assert!(
                dc.focused.as_deref() == Some("notes.txt")
                    && dc.selected.is_empty()
                    && host.app().browser().location_at(1).is_none()
            );
            press(&mut host, Key::Down, Mods::default());
            assert_eq!(seen(&host, LIST).focused.as_deref(), Some("report.md"));

            // 5) Empty and unreadable folder status reporting.
            let empty = tempfile::tempdir().expect("empty");
            host.app().open(Location::local(empty.path()));
            let msg = "This directory is empty".to_owned();
            let es = wait(&mut host, LIST, "empty", |s| {
                s.list.as_ref().is_some_and(|[_, d]| *d == msg)
            });
            assert!(es.entries.is_empty() && es.texts.contains(&msg) && es.keyboard);

            let lock_root = tempfile::tempdir().expect("lock");
            let locked = lock_root.path().join("locked");
            std::fs::create_dir(&locked).expect("dir");
            std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o000))
                .expect("chmod");
            if std::fs::read_dir(&locked).is_err() {
                host.app().open(Location::local(&locked));
                let said = wait(&mut host, LIST, "locked", |s| {
                    s.list
                        .as_ref()
                        .is_some_and(|[_, d]| !d.is_empty() && d != "Files")
                });
                assert!(said.texts.contains(&said.list.clone().expect("list")[1]));
            }
            std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o755))
                .expect("chmod");

            // 6) Back preserves scroll left with no cursor and sets cursor on came-from entry.
            let tall = tempfile::tempdir().expect("tall");
            for i in 0..300 {
                std::fs::create_dir(tall.path().join(format!("folder-{i:03}"))).expect("mkdir");
            }
            let root_name = Location::local(tall.path()).display_name();
            host.app().open(Location::local(tall.path()));
            listed::<crate::list::List>(&mut host, &root_name);
            host.runtime().update(|a, _| {
                let (src, col) = crate::list::List::single_mut(a).pane.parts_mut();
                let _ = col.selection.restore(&Position::default());
                col.note_selection(src);
                crate::shell::publish(a);
            });
            idle(&mut host);
            wheel(&mut host, -40.0, 120);
            let left = drawn(&host);
            assert!(
                left.first().map(String::as_str) != Some("folder-000")
                    && cursor::<crate::list::List>(&host).is_none()
            );
            host.app()
                .open(Location::local(tall.path().join("folder-030")));
            listed::<crate::list::List>(&mut host, "folder-030");
            press(
                &mut host,
                Key::Left,
                Mods {
                    alt: true,
                    ..Mods::default()
                },
            );
            listed::<crate::list::List>(&mut host, &root_name);
            assert_eq!(drawn(&host), left);
            assert_eq!(
                browser_holds(&host),
                (Vec::new(), Some("folder-030".into()))
            );
            press(&mut host, Key::Down, Mods::default());
            assert_eq!(seen(&host, LIST).focused.as_deref(), Some("folder-031"));
        },
    );
}

#[test]
fn icons_grid_mode_nav_range_and_folder_open() {
    hosted_in(
        MODULE,
        "grid",
        "icons_grid_mode_nav_range_and_folder_open",
        |mut host| {
            let folder = fixture();
            let first = open(&mut host, ICONS, folder.path());
            assert!(first.names() == FIXTURE && first.focused.as_deref() == Some("archive"));
            assert_browser_agrees(&host, ICONS, "grid launch");

            press(&mut host, Key::Right, Mods::default());
            press(&mut host, Key::Right, shift());
            let s = seen(&host, ICONS);
            assert!(
                s.focused.as_deref() == Some("pictures") && s.selected == ["documents", "pictures"]
            );
            assert_browser_agrees(&host, ICONS, "grid shift");

            double_click(&mut host, ICONS, "documents");
            let dc = wait(&mut host, ICONS, "docs", |s| {
                s.pane.as_ref().is_some_and(|[n, _]| n == "documents") && s.focused.is_some()
            });
            assert!(dc.focused.as_deref() == Some("notes.txt") && dc.selected.is_empty());
            press(&mut host, Key::Right, Mods::default());
            assert_eq!(seen(&host, ICONS).focused.as_deref(), Some("report.md"));
        },
    );
}

mod filter;
mod focus;
