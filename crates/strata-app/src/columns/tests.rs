// SPDX-License-Identifier: MIT

use std::{
    path::{Path, PathBuf},
    time::Instant,
};

use rune::{Key, KeyEvent, Mods};
use serde_json::Value;
use strata_components::{contract::EntrySource, thumbnails::State};
use strata_core::model::Location;

use super::{Load, mirror};
use crate::{
    App,
    host::offscreen::Offscreen,
    test_support::{PATIENCE, fixture, folder_of, send_key, view},
};

mod dnd;
mod fills;
mod filter;
mod keys;
mod press;
mod rename;
mod saved;
mod tab_location;

const MODULE: &str = "columns::tests";
const FIXTURE: [&str; 5] = ["archive", "documents", "pictures", "readme.md", "todo.txt"];

fn hosted(name: &str, run: impl FnOnce(Offscreen)) {
    crate::test_support::hosted(MODULE, name, run);
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Pane {
    name: String,
    desc: String,
    rows: Vec<(String, bool)>,
}

impl Pane {
    fn names(&self) -> Vec<&str> {
        self.rows.iter().map(|(n, _)| n.as_str()).collect()
    }
    fn selected(&self) -> Vec<&str> {
        self.rows
            .iter()
            .filter(|(_, s)| *s)
            .map(|(n, _)| n.as_str())
            .collect()
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct Seen {
    panes: Vec<Pane>,
    focused: Option<String>,
    directory: Option<String>,
}

impl Seen {
    fn pane(&self, name: &str) -> Option<&Pane> {
        self.panes.iter().find(|p| p.name == name)
    }
    fn pane_names(&self) -> Vec<&str> {
        self.panes.iter().map(|p| p.name.as_str()).collect()
    }
}

fn text(node: &Value, field: &str) -> String {
    node[field].as_str().unwrap_or_default().to_owned()
}

fn find<'a>(node: &'a Value, wanted: &dyn Fn(&Value) -> bool) -> Vec<&'a Value> {
    fn walk<'a>(n: &'a Value, out: &mut Vec<&'a Value>, wanted: &dyn Fn(&Value) -> bool) {
        for c in n["children"].as_array().map_or(&[][..], Vec::as_slice) {
            if wanted(c) {
                out.push(c);
            } else {
                walk(c, out, wanted);
            }
        }
    }
    let mut out = Vec::new();
    walk(node, &mut out, wanted);
    out
}

fn seen(host: &Offscreen) -> Seen {
    let tree = host.tree();
    let is_pane = |n: &Value| n["description"] == "Columns view";
    let panes = find(&tree, &is_pane).into_iter().map(|group| {
        let list = find(group, &|n| n["role"] == "list-box")
            .first()
            .copied()
            .unwrap_or(&Value::Null);
        let rows = find(list, &|n| n["role"] == "list-box-option")
            .into_iter()
            .map(|r| {
                (
                    text(r, "name"),
                    r["states"]
                        .as_array()
                        .is_some_and(|s| s.iter().any(|h| h == "selected")),
                )
            })
            .collect();
        Pane {
            name: text(group, "name"),
            desc: text(list, "description"),
            rows,
        }
    });
    let strip = find(&tree, &|n| n["activeDescendant"].is_string());
    let active = strip.first().map(|s| &s["activeDescendant"]);
    let is_active = |n: &Value| Some(&n["key"]) == active;
    let focused = find(&tree, &is_active)
        .first()
        .filter(|r| r["role"] == "list-box-option")
        .map(|r| text(r, "name"));
    let directory = find(&tree, &is_pane)
        .into_iter()
        .find(|g| !find(g, &is_active).is_empty())
        .map(|g| text(g, "name"));
    Seen {
        panes: panes.collect(),
        focused,
        directory,
    }
}

fn wait(host: &mut Offscreen, what: &str, done: impl Fn(&Seen) -> bool) -> Seen {
    let ok = host.run_until(PATIENCE, |h| done(&seen(h)));
    let s = seen(host);
    assert!(ok, "waited for {what}; got {s:#?}");
    s
}
fn idle(host: &mut Offscreen) {
    view::idle(host);
}
fn settings_file() -> PathBuf {
    strata_core::storage::config_directory().join("settings.toml")
}
fn save_settings(contents: &str) {
    let file = settings_file();
    std::fs::create_dir_all(file.parent().expect("dir")).expect("mkdir");
    std::fs::write(file, contents).expect("settings");
}
fn folder_name(folder: &Path) -> String {
    Location::local(folder).display_name()
}
fn host_listed(seen: &Seen, name: &str) -> bool {
    seen.pane(name).is_some_and(|p| !p.rows.is_empty())
}
fn open(host: &mut Offscreen, folder: &Path) -> Seen {
    host.app().open(Location::local(folder));
    let name = folder_name(folder);
    let listed = wait(host, "listing", |s| {
        s.pane(&name).is_some() && host_listed(s, &name)
    });
    idle(host);
    listed
}

fn row_pt(host: &mut Offscreen, depth: usize, name: &str, icon: bool) -> (f32, f32) {
    let seg = format!("/{}/", host.app().columns.column_key(depth).expect("col"));
    let [x, y, w, h] = host
        .runtime()
        .elements()
        .into_iter()
        .find(|el| {
            !el.exiting
                && el.text.as_deref() == Some(name)
                && el.path.contains(&seg)
                && el.path.contains("/viewport/rows/")
        })
        .expect("row")
        .visible;
    (
        if icon {
            (x - 10.0).max(1.0)
        } else {
            x + w.min(24.0) / 2.0
        },
        y + h / 2.0,
    )
}

fn ptr(host: &mut Offscreen, (x, y): (f32, f32), down: bool) {
    if down {
        host.runtime().pointer_move(x, y);
        host.turn();
        host.runtime().pointer_down(x, y);
    } else {
        host.runtime().pointer_up(x, y);
    }
    host.turn();
    idle(host);
}
fn click_pt(host: &mut Offscreen, pt: (f32, f32)) {
    ptr(host, pt, true);
    ptr(host, pt, false);
}

fn send(host: &mut Offscreen, chord: &str) {
    let mut mods = Mods::default();
    let mut parts: Vec<&str> = chord.split('+').collect();
    let name = parts.pop().expect("key");
    for m in parts {
        match m {
            "shift" => mods.shift = true,
            "ctrl" => mods.ctrl = true,
            "alt" => mods.alt = true,
            other => panic!("mod {other}"),
        }
    }
    let key = match name {
        "Down" => Key::Down,
        "Up" => Key::Up,
        "Left" => Key::Left,
        "Right" => Key::Right,
        "Home" => Key::Home,
        "End" => Key::End,
        "Page_Down" => Key::PageDown,
        "Return" => Key::Enter,
        "Escape" => Key::Escape,
        "Tab" => Key::Tab,
        "BackSpace" => Key::Backspace,
        "F2" => Key::Function(2),
        "F5" => Key::Function(5),
        "period" => Key::Text(".".into()),
        _ => Key::Text(name.into()),
    };
    send_key(host, KeyEvent { key, mods });
}

fn press(host: &mut Offscreen, chord: &str) {
    send(host, chord);
    idle(host);
}
fn rest(host: &mut Offscreen) {
    host.run_until(mirror::WAIT * 3, |_| false);
    idle(host);
}

fn assert_browser_agrees(host: &Offscreen, after: &str) {
    let s = seen(host);
    let b = host.app().browser();
    assert_eq!(
        b.focused_entry().map(|e| e.display_name),
        s.focused,
        "{after}"
    );
    assert_eq!(
        b.active_location().map(|l| l.display_name()),
        s.directory,
        "{after}"
    );
    for (depth, pane) in s.panes.iter().enumerate() {
        let sel = b.selected_positions(depth);
        let names: Vec<String> = b
            .with_column_entries(depth, |es| {
                sel.iter().map(|p| es[*p].display_name.clone()).collect()
            })
            .unwrap_or_default();
        assert_eq!(
            (b.location_at(depth).expect("col").display_name(), names),
            (
                pane.name.clone(),
                pane.selected().into_iter().map(str::to_owned).collect()
            ),
            "{after}"
        );
    }
    assert_eq!(b.location_at(s.panes.len()), None, "{after}");
}

fn centre_of(host: &mut Offscreen, pane: &str, name: &str) -> (f32, f32) {
    let tree = host.tree();
    let group = find(&tree, &|n| {
        n["description"] == "Columns view" && n["name"] == pane
    });
    let key = text(
        find(group[0], &|n| {
            n["role"] == "list-box-option" && n["name"] == name
        })[0],
        "key",
    );
    let [x, y, w, h] = host
        .runtime()
        .elements()
        .into_iter()
        .find(|el| !el.exiting && el.key.as_deref() == Some(key.as_str()))
        .expect("row")
        .visible;
    (x + w / 2.0, y + h / 2.0)
}

fn click(host: &mut Offscreen, pane: &str, name: &str) {
    let (x, y) = centre_of(host, pane, name);
    host.runtime().pointer_move(x, y);
    host.runtime().pointer_down(x, y);
    host.turn();
    host.runtime().pointer_up(x, y);
    idle(host);
}

fn assert_hidden_dimming(host: &mut Offscreen, mode: &'static str, dims_files: bool) {
    host.runtime().update(move |a: &mut App, tx| {
        let _ = crate::shell::show_view(a, mode, tx);
    });
    idle(host);
    let hidden_op = strata_kit::slots::collection::hidden_opacity(&host.app().look);
    let file_op = strata_kit::slots::collection::file_icon_opacity(&host.app().look);
    let source: &dyn EntrySource = match mode {
        "columns" => &host.app().columns.listings.columns[0],
        "list" => host.app().list.single.pane.source(),
        "icons" => host.app().icons.single.pane.source(),
        other => unreachable!("{other}"),
    };
    let id_of = |name: &str| {
        (0..source.len())
            .map(|i| source.entry(i))
            .find(|e| e.name == name)
            .unwrap_or_else(|| panic!("{mode}: missing {name}"))
            .id
            .get()
    };
    let ids = [
        (".cache", id_of(".cache"), hidden_op, hidden_op),
        (".hidden.txt", id_of(".hidden.txt"), hidden_op, hidden_op),
        ("archive", id_of("archive"), 1.0, 1.0),
        (
            "readme.md",
            id_of("readme.md"),
            1.0,
            if dims_files { file_op } else { 1.0 },
        ),
    ];
    let elements = host.runtime_ref().elements();
    for (name, id, want_label, want_glyph) in ids {
        let needle = format!("/row-{id}/");
        for (part, want) in [
            (strata_components::collection::element::LABEL, want_label),
            (strata_components::thumbnails::GLYPH, want_glyph),
        ] {
            let op = elements
                .iter()
                .find(|e| !e.exiting && e.path.contains(&needle) && e.key.as_deref() == Some(part))
                .unwrap_or_else(|| panic!("{mode}: missing {part} for {name}"))
                .opacity;
            assert!(
                (op - want).abs() < 1e-4,
                "{mode} {name} {part}: got {op}, want {want}"
            );
        }
    }
    if mode == "columns" {
        let chevron_op = |id: u64| {
            let needle = format!("/row-{id}/");
            elements
                .iter()
                .find(|e| {
                    !e.exiting && e.path.contains(&needle) && e.key.as_deref() == Some("chevron")
                })
                .unwrap_or_else(|| panic!("columns: missing chevron for row-{id}"))
                .opacity
        };
        let hidden_dir_chevron = chevron_op(ids[0].1);
        let visible_dir_chevron = chevron_op(ids[2].1);
        assert!(
            hidden_dir_chevron < visible_dir_chevron,
            "columns hidden folder chevron ({hidden_dir_chevron}) should be dimmer than visible ({visible_dir_chevron})"
        );
    }
}

#[test]
fn columns_core_lifecycle_mirror_clicks_disk_thumbs_undo_and_type_to_search() {
    hosted(
        "columns_core_lifecycle_mirror_clicks_disk_thumbs_undo_and_type_to_search",
        |mut host| {
            // 1) Large 10k folder copies each row once.
            let big = tempfile::tempdir().expect("big");
            for i in 0..10_000 {
                std::fs::write(big.path().join(format!("item-{i:05}.txt")), "").expect("w");
            }
            host.app().open(Location::local(big.path()));
            assert!(
                host.run_until(PATIENCE, |h| h.app().columns.load(0) == Some(&Load::Listed)
                    && h.app().columns.rows_shown(0) == 10_000)
            );
            assert_eq!(host.app().rows_copied(), 10_000);

            // 2) Listing order, browser sync, mirror wait, pointer-move cancel, empty column status.
            let folder = fixture();
            let root = folder_name(folder.path());
            let first = open(&mut host, folder.path());
            assert!(
                first.panes[0].names() == FIXTURE && first.focused.as_deref() == Some("archive")
            );
            assert_browser_agrees(&host, "launch");

            let parked = centre_of(&mut host, &root, "todo.txt");
            host.runtime().pointer_move(parked.0, parked.1);
            idle(&mut host);
            let pressed = Instant::now();
            send(&mut host, "Down");
            host.turn();
            assert_eq!(seen(&host).pane_names(), [root.as_str()]);
            let mirrored = wait(&mut host, "docs", |s| {
                s.pane("documents").is_some_and(|p| p.rows.len() == 3)
            });
            assert!(pressed.elapsed() >= mirror::WAIT && mirrored.panes[1].selected().is_empty());
            assert_browser_agrees(&host, "mirror");

            host.runtime().pointer_move(parked.0, parked.1);
            idle(&mut host);
            let copied = host.app().rows_copied();
            send(&mut host, "Down");
            send(&mut host, "Down");
            wait(&mut host, "close", |s| s.panes.len() == 1);
            send(&mut host, "Up");
            host.turn();
            host.runtime().pointer_move(parked.0, parked.1 + 1.0);
            rest(&mut host);
            assert!(
                seen(&host).pane_names() == [root.as_str()] && host.app().rows_copied() == copied
            );

            press(&mut host, "Home");
            let empty_seen = wait(&mut host, "empty", |s| {
                s.panes
                    .get(1)
                    .is_some_and(|p| p.desc == "This directory is empty")
            });
            assert!(empty_seen.panes[1].rows.is_empty());

            // 3) Click opens folder/file, parent file click closes child, Alt history + thumb viewers cleanup.
            let in_docs = |s: &Seen| {
                host_listed(s, "documents") && s.directory.as_deref() == Some("documents")
            };
            click(&mut host, &root, "documents");
            wait(&mut host, "docs", in_docs);
            assert_eq!(host.app().columns.thumbs.viewers(), 2);
            click(&mut host, "documents", "report.md");
            wait(&mut host, "report", |s| {
                s.focused.as_deref() == Some("report.md")
            });
            click(&mut host, &root, "todo.txt");
            wait(&mut host, "close", |s| {
                s.panes.len() == 1 && s.focused.as_deref() == Some("todo.txt")
            });
            assert_browser_agrees(&host, "parent file");

            click(&mut host, &root, "documents");
            wait(&mut host, "docs", in_docs);
            press(&mut host, "alt+Up");
            let left = wait(&mut host, "up", |s| {
                s.directory.as_deref() == Some(root.as_str())
                    && s.focused.as_deref() == Some("documents")
            });
            assert_eq!(left.panes[0].selected(), ["documents"]);
            rest(&mut host);
            assert!(
                seen(&host).pane_names() == [root.as_str()]
                    && host.app().columns.thumbs.viewers() == 1
            );
            press(&mut host, "alt+Left");
            wait(&mut host, "back", in_docs);

            // 4) Sibling column requests thumbnails; plain letters jump when type_to_search = false.
            let img = tempfile::tempdir().expect("img");
            for (d, f) in [("a", "one.png"), ("b", "two.png")] {
                std::fs::create_dir(img.path().join(d)).expect("mkdir");
                std::fs::write(img.path().join(d).join(f), f).expect("w");
            }
            let img_root = folder_name(img.path());
            open(&mut host, img.path());
            for (d, f) in [("a", "one.png"), ("b", "two.png")] {
                click(&mut host, &img_root, d);
                wait(&mut host, d, |s| {
                    s.pane(d).is_some_and(|p| p.names() == [f])
                });
                rest(&mut host);
                let key = host.app().columns.listings.columns[1]
                    .entry(0)
                    .thumbnail
                    .expect("thumb");
                assert_ne!(
                    crate::shell::thumbnails(host.app()).state(key),
                    State::Empty
                );
            }

            open(&mut host, folder.path());
            host.runtime().update(|a: &mut App, _| {
                crate::shell::saved(a).change(|s| s.type_to_search = false);
                crate::shell::live_keys(a).follow(crate::shell::preferences(a));
            });
            idle(&mut host);
            press(&mut host, "j");
            wait(&mut host, "j", |s| {
                s.focused.as_deref() == Some("documents")
            });
            press(&mut host, "k");
            wait(&mut host, "k", |s| s.focused.as_deref() == Some("archive"));

            // 5) Hidden toggle, disk create/remove/cursor-remove, move+undo neighbour focus, unreadable Retry.
            let disk = fixture();
            std::fs::create_dir(disk.path().join(".cache")).expect("cache");
            open(&mut host, disk.path());
            press(&mut host, "ctrl+period");
            wait(&mut host, "shown", |s| s.panes[0].rows.len() == 7);
            for (mode, dims_files) in [("columns", true), ("list", false), ("icons", true)] {
                assert_hidden_dimming(&mut host, mode, dims_files);
            }
            host.runtime().update(|a: &mut App, tx| {
                let _ = crate::shell::show_view(a, "columns", tx);
            });
            idle(&mut host);
            press(&mut host, "ctrl+h");
            wait(&mut host, "gone", |s| s.panes[0].rows.len() == 5);
            std::fs::write(disk.path().join("late.txt"), "late").expect("w");
            wait(&mut host, "late", |s| {
                s.panes[0].names().contains(&"late.txt")
            });
            std::fs::remove_file(disk.path().join("readme.md")).expect("rm");
            wait(&mut host, "rm", |s| {
                !s.panes[0].names().contains(&"readme.md")
            });
            std::fs::remove_dir(disk.path().join("archive")).expect("rmdir");
            wait(&mut host, "next", |s| {
                !s.panes[0].names().contains(&"archive")
                    && s.focused.as_deref() == Some("documents")
            });

            let mv = folder_of(&["alpha.txt", "beta.txt", "gamma.txt"]);
            let target = mv.path().join("target");
            std::fs::create_dir(&target).expect("target");
            open(&mut host, mv.path());
            press(&mut host, "Down");
            press(&mut host, "Down");
            wait(&mut host, "beta", |s| {
                s.focused.as_deref() == Some("beta.txt")
            });
            let (from, into) = (mv.path().join("beta.txt"), target.clone());
            host.runtime().update(move |a: &mut App, _| {
                crate::transfer::start_drop_transfer(
                    a,
                    Location::local(&into),
                    vec![Location::local(&from)],
                    true,
                );
            });
            assert!(host.run_until(PATIENCE, |_| target.join("beta.txt").exists()));
            wait(&mut host, "gamma", |s| {
                s.focused.as_deref() == Some("gamma.txt") && s.panes[0].selected().is_empty()
            });
            host.runtime().update(|a: &mut App, tx| {
                crate::commands::run(a, "undo", crate::commands::On::Focus, tx);
            });
            wait(&mut host, "restored", |s| {
                s.panes[0].names().contains(&"beta.txt")
            });
            assert!(mv.path().join("beta.txt").exists());

            host.app()
                .open(Location::local(disk.path().join("never-made")));
            assert!(host.run_until(PATIENCE, |h| matches!(
                h.app().columns.load(0),
                Some(Load::Failed(_))
            )));
            idle(&mut host);
            assert_eq!(
                find(&host.tree(), &|n| n["role"] == "button"
                    && n["name"] == "Retry")
                .len(),
                1
            );

            // 6) F5 reload preserves Columns mid-scroll offset and selection.
            let tall = tempfile::tempdir().expect("tall");
            for i in 1..=70 {
                std::fs::write(tall.path().join(format!("entry-{i:02}.txt")), "x").expect("w");
            }
            open(&mut host, tall.path());
            press(&mut host, "Home");
            let scroll = |h: &mut Offscreen| {
                h.app_mut()
                    .columns
                    .leading_marquee_parts()
                    .map_or(0.0, |(_, c, _)| c.scroll_offset())
            };
            view::wheel(&mut host, -40.0, 5);
            let before = scroll(&mut host);
            assert!(before >= 100.0);
            let copied = host.app().rows_copied();
            press(&mut host, "F5");
            assert!(host.run_until(PATIENCE, |h| {
                h.app().rows_copied() > copied
                    && h.app().columns.load(0) == Some(&Load::Listed)
                    && h.app().columns.rows_shown(0) == 70
            }));
            idle(&mut host);
            assert!(
                (scroll(&mut host) - before).abs() < 1.0
                    && view::browser_holds(&host)
                        == (vec!["entry-01.txt".into()], Some("entry-01.txt".into()))
            );
        },
    );
}

fn with_marked_documents(name: &str, check: impl FnOnce(&mut Offscreen, &Path)) {
    view::hosted_with(
        MODULE,
        "columns",
        "tenxer_mode = true\nlist_folder_clicks = 1\nsingle_click_previews = false\n".into(),
        name,
        |mut host| {
            let root = fixture();
            open(&mut host, root.path());
            click(&mut host, &folder_name(root.path()), "documents");
            wait(&mut host, "documents", |s| host_listed(s, "documents"));
            idle(&mut host);
            for chord in ["g", "g", " ", " "] {
                press(&mut host, chord);
            }
            assert_eq!(host.app().browser().filled_entries(1).len(), 2);
            check(&mut host, root.path());
        },
    );
}

#[test]
fn basket_parent_menu_confirms_only_the_clicked_file() {
    with_marked_documents(
        "basket_parent_menu_confirms_only_the_clicked_file",
        |host, root| {
            check_trash_menu(host, 0, "todo.txt", "Move 1 item to Trash?");
            assert!(root.join("todo.txt").exists());
        },
    );
}

#[test]
fn basket_folder_click_keeps_space_selection_on_return() {
    with_marked_documents(
        "basket_folder_click_keeps_space_selection_on_return",
        |host, root| {
            click(host, &folder_name(root), "readme.md");
            idle(host);
            click(host, &folder_name(root), "documents");
            wait(host, "documents", |s| host_listed(s, "documents"));
            idle(host);
            assert_eq!(host.app().browser().filled_entries(1).len(), 2);
            for chord in ["g", "g", " ", " ", " "] {
                press(host, chord);
            }
            let marked = crate::basket::targets(host.app(), &crate::commands::On::Focus).unwrap();
            assert_eq!(
                marked
                    .iter()
                    .map(|e| e.display_name.as_str())
                    .collect::<Vec<_>>(),
                ["spreadsheet.csv"]
            );
        },
    );
}

fn check_trash_menu(host: &mut Offscreen, depth: usize, file: &str, title: &str) {
    let pt = row_pt(host, depth, file, false);
    view::right_click_at(host, pt);
    view::choose(host, "Move to Trash");
    let tree = host.tree();
    let dialogs = view::all(&tree, &|n| n["role"] == "dialog" && n["name"] == title);
    assert_eq!(dialogs.len(), 1, "{title}");
    assert!(dialogs[0].to_string().contains(file));
    press(host, "Escape");
}

#[test]
fn basket_menu_distinguishes_unmarked_and_marked_rows_across_folders() {
    with_marked_documents(
        "basket_menu_distinguishes_unmarked_and_marked_rows_across_folders",
        |host, root| {
            click(host, &folder_name(root), "pictures");
            wait(host, "pictures", |s| host_listed(s, "pictures"));
            idle(host);
            for chord in ["g", "g", " "] {
                press(host, chord);
            }
            check_trash_menu(host, 1, "photo.txt", "Move 1 item to Trash?");
            check_trash_menu(host, 1, "diagram.txt", "Move 3 items to Trash?");
            assert!(root.join("pictures/photo.txt").exists());
            let pt = row_pt(host, 1, "photo.txt", false);
            view::right_click_at(host, pt);
            view::choose(host, "Copy");
            for file in [
                "pictures/photo.txt",
                "pictures/diagram.txt",
                "documents/notes.txt",
                "documents/report.md",
            ] {
                let id = crate::shell::id_of(host.app(), &Location::local(root.join(file)));
                assert_eq!(
                    crate::clipboard::marks(host.app(), id).copied,
                    file == "pictures/photo.txt",
                    "{file}"
                );
            }
        },
    );
}
