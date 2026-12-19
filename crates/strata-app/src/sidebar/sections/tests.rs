// SPDX-License-Identifier: MIT

use rune::{Key, KeyEvent, Mods};
use strata_components::sidebar::Section;
use strata_core::model::Location;
use strata_desktop::settings::sidebar_sections;
use strata_fs::adapters::bookmarks;

use super::{
    super::{
        KEY,
        places::pin_uri,
        tests::{
            act, bounds_of, click_key, drag, focused, home, keyed, menu_names, pin_line, seed_pins,
            wait_key,
        },
    },
    dialog,
};
use crate::{
    host::offscreen::Offscreen,
    shell,
    test_support::{
        PATIENCE, hosted_after,
        view::{idle, press, text},
    },
};

const MODULE: &str = "sidebar::sections::tests";
const MOVE_TO: &str = "sidebar-menu-item-section-move-to";

fn heading(id: u32) -> String {
    Section::Custom(id).heading_key(KEY)
}

/// The key of "Move to Section"'s row for `target`: a section's id, `pinned` or `new`.
fn move_target(target: &str) -> String {
    format!("{MOVE_TO}-sub-item-section-move-to:{target}")
}

/// The saved sections, as id, name and pins.
fn saved(host: &Offscreen) -> Vec<(u32, String, Vec<String>)> {
    shell::preferences(host.app())
        .sidebar_sections
        .iter()
        .map(|section| (section.id, section.name.clone(), section.pins.clone()))
        .collect()
}

/// Opens the menu of the row or heading at `anchor` and chooses down `rows`.
fn choose(host: &mut Offscreen, anchor: &str, rows: &[&str]) {
    click_key(host, anchor, true);
    for row in rows {
        wait_key(host, row);
        click_key(host, row, false);
    }
}

/// Makes `folders` in the home folder and pins them, in order.
fn seed_folders(folders: &[&str]) {
    let mut pins = String::new();
    for folder in folders {
        std::fs::create_dir_all(home().join(folder)).unwrap();
        pins.push_str(&pin_line(&home().join(folder), folder));
    }
    seed_pins(&pins);
}

fn type_name(host: &mut Offscreen, name: &str) {
    for ch in name.chars() {
        host.runtime().key(KeyEvent {
            key: Key::Text(ch.to_string()),
            mods: Mods::default(),
        });
    }
    idle(host);
}

fn disabled(host: &Offscreen, key: &str) -> bool {
    keyed(&host.tree(), key).expect(key)["states"]
        .as_array()
        .is_some_and(|states| states.iter().any(|state| state == "disabled"))
}

/// The open dialog's key, once its name field is shown.
fn dialog_key(host: &mut Offscreen) -> String {
    let key = dialog::open_key(host.app()).expect("the section dialog is open");
    wait_key(host, &format!("{key}-input"));
    key
}

#[test]
fn sections_are_made_filled_renamed_moved_folded_and_removed_from_the_sidebar_menus() {
    hosted_after(
        MODULE,
        "sections_are_made_filled_renamed_moved_folded_and_removed_from_the_sidebar_menus",
        || seed_folders(&["work", "notes", "music"]),
        |mut host| {
            let pin = |name: &str| Location::local(home().join(name));
            let row = |name: &str| crate::sidebar::pin_key(&pin(name));
            let uri = |name: &str| pin_uri(&pin(name)).unwrap();
            let shown = |host: &Offscreen| crate::sidebar::visible_pins(host.app());
            wait_key(&mut host, &row("work"));

            // PINNED's heading offers a new section. A blank name cannot be saved; a name
            // makes the section, whose heading says it as typed and takes the focus.
            click_key(&mut host, "sidebar-heading-pinned", true);
            assert!(
                host.run_until(PATIENCE, |h| menu_names(h) == ["New Section…"]),
                "{:?}",
                menu_names(&host)
            );
            click_key(&mut host, "sidebar-menu-item-section-new", false);
            let primary = format!("{}-primary", dialog_key(&mut host));
            assert!(disabled(&host, &primary));
            type_name(&mut host, "Work");
            press(&mut host, Key::Enter, Mods::default());
            assert_eq!(saved(&host), [(1, "Work".to_owned(), Vec::new())]);
            assert_eq!(text(&wait_key(&mut host, &heading(1)), "name"), "Work");
            assert!(
                host.run_until(PATIENCE, |h| focused(&h.tree()).as_deref()
                    == Some(heading(1).as_str())),
                "{:?}",
                focused(&host.tree())
            );

            // A pin's menu moves it under the section, which draws after PINNED's pins.
            choose(&mut host, &row("work"), &[MOVE_TO, &move_target("1")]);
            assert_eq!(saved(&host), [(1, "Work".to_owned(), vec![uri("work")])]);
            assert_eq!(shown(&host), [pin("notes"), pin("music"), pin("work")]);

            // New Section… on a pin's menu refuses a taken name whatever its case, and makes
            // the section with that pin under it.
            choose(&mut host, &row("notes"), &[MOVE_TO, &move_target("new")]);
            let key = dialog_key(&mut host);
            type_name(&mut host, "work");
            assert!(
                keyed(&host.tree(), &format!("{key}-error")).is_some()
                    && disabled(&host, &format!("{key}-primary"))
            );
            for _ in 0..4 {
                press(&mut host, Key::Backspace, Mods::default());
            }
            type_name(&mut host, "Media");
            press(&mut host, Key::Enter, Mods::default());
            assert_eq!(
                saved(&host),
                [
                    (1, "Work".to_owned(), vec![uri("work")]),
                    (2, "Media".to_owned(), vec![uri("notes")]),
                ]
            );

            // The keyboard opens a heading's menu too. The last section can only move up;
            // moved, its pins draw first.
            host.runtime().update(|_, tx| tx.focus(heading(2), true));
            press(&mut host, Key::ContextMenu, Mods::default());
            assert!(
                host.run_until(PATIENCE, |h| menu_names(h)
                    == [
                        "Rename Section…",
                        "Move Section Up",
                        "Move Section Down",
                        "New Section…",
                        "Remove Section",
                    ]),
                "{:?}",
                menu_names(&host)
            );
            assert!(disabled(&host, "sidebar-menu-item-section-move-down"));
            click_key(&mut host, "sidebar-menu-item-section-move-up", false);
            assert_eq!(shown(&host), [pin("music"), pin("notes"), pin("work")]);

            // Renaming keeps the section's pins and its place.
            choose(
                &mut host,
                &heading(2),
                &["sidebar-menu-item-section-rename"],
            );
            dialog_key(&mut host);
            type_name(&mut host, "Tunes");
            press(&mut host, Key::Enter, Mods::default());
            assert_eq!(
                saved(&host),
                [
                    (2, "Tunes".to_owned(), vec![uri("notes")]),
                    (1, "Work".to_owned(), vec![uri("work")]),
                ]
            );
            assert_eq!(text(&wait_key(&mut host, &heading(2)), "name"), "Tunes");

            // A folded section hides its pins, and the fold is saved with the section.
            let folded = |host: &Offscreen| {
                let sections = &shell::preferences(host.app()).sidebar_sections;
                sections.iter().map(|s| s.collapsed).collect::<Vec<_>>()
            };
            click_key(&mut host, &heading(1), false);
            assert!(
                folded(&host) == [false, true]
                    && keyed(&host.tree(), &row("work")).is_none()
                    && keyed(&host.tree(), &row("notes")).is_some()
            );
            click_key(&mut host, &heading(1), false);
            assert_eq!(folded(&host), [false, false]);

            // Renaming a pin changes only the sidebar. An unpinned folder loses the alias and
            // leaves its section, which stays, empty.
            let before = bookmarks::current();
            choose(&mut host, &row("work"), &["sidebar-menu-item-pin-rename"]);
            idle(&mut host);
            type_name(&mut host, "Backups");
            press(&mut host, Key::Enter, Mods::default());
            assert_eq!(text(&wait_key(&mut host, &row("work")), "name"), "Backups");
            assert_eq!(bookmarks::current(), before);
            assert!(home().join("work").is_dir());
            choose(&mut host, &row("work"), &["sidebar-menu-item-unpin"]);
            assert!(
                host.run_until(PATIENCE, |h| shown(h) == [pin("music"), pin("notes")]
                    && saved(h)[1].2.is_empty()
                    && shell::preferences(h.app()).pin_aliases.is_empty()),
                "{:?}",
                saved(&host)
            );
            assert!(keyed(&host.tree(), &heading(1)).is_some());

            // Removing a section returns its pins to PINNED, and the focus its heading held
            // to a row still listed.
            choose(
                &mut host,
                &heading(2),
                &["sidebar-menu-item-section-remove"],
            );
            assert_eq!(saved(&host), [(1, "Work".to_owned(), Vec::new())]);
            assert_eq!(shown(&host), [pin("notes"), pin("music")]);
            idle(&mut host);
            assert!(keyed(&host.tree(), &heading(2)).is_none());
            assert!(
                focused(&host.tree()).is_some_and(|key| key.starts_with(KEY)),
                "{:?}",
                focused(&host.tree())
            );
        },
    );
}

/// The bookmarks' folders, in their order.
fn bookmarked() -> Vec<Location> {
    let pinned = bookmarks::current();
    pinned.into_iter().map(|(location, _)| location).collect()
}

#[test]
fn a_pin_dragged_out_of_its_section_lists_where_it_was_dropped_in_another() {
    const FOLDERS: [&str; 4] = ["work", "notes", "music", "photos"];
    hosted_after(
        MODULE,
        "a_pin_dragged_out_of_its_section_lists_where_it_was_dropped_in_another",
        || seed_folders(&FOLDERS),
        |mut host| {
            let pin = |name: &str| Location::local(home().join(name));
            let row = |name: &str| crate::sidebar::pin_key(&pin(name));
            let uri = |name: &str| pin_uri(&pin(name)).unwrap();
            let listed = |host: &Offscreen, section: Section| {
                host.app().sidebar.listed.locations_in(section)
            };
            let middle = |host: &mut Offscreen, key: &str| {
                let [x, y, w, h] = bounds_of(host, key);
                (x + w / 2.0, y + h / 2.0)
            };
            wait_key(&mut host, &row("work"));
            let media = [uri("music"), uri("photos")];
            act(&mut host, |app, _| {
                super::change(app, |sections| {
                    let id = sidebar_sections::add(sections, "Media");
                    sidebar_sections::assign(sections, &media, id)
                })
            });
            wait_key(&mut host, &heading(1));

            // PINNED's first pin, dropped between the section's two, lists between them there
            // and among the bookmarks. Its folder stays where it is.
            let from = middle(&mut host, &row("work"));
            let (above, below) = (
                middle(&mut host, &row("music")),
                middle(&mut host, &row("photos")),
            );
            drag(&mut host, from, (from.0, (above.1 + below.1) / 2.0), true);
            assert_eq!(listed(&host, Section::Pinned), [pin("notes")]);
            assert_eq!(
                listed(&host, Section::Custom(1)),
                [pin("music"), pin("work"), pin("photos")]
            );
            let moved = ["notes", "music", "work", "photos"].map(pin);
            assert!(
                host.run_until(PATIENCE, |_| bookmarked() == moved),
                "{:?}",
                bookmarked()
            );
            assert!(FOLDERS.iter().all(|folder| home().join(folder).is_dir()));

            // A section's pin dropped on PINNED's heading leads PINNED again.
            let from = middle(&mut host, &row("photos"));
            let onto = middle(&mut host, "sidebar-heading-pinned");
            drag(&mut host, from, (from.0, onto.1), true);
            assert_eq!(
                listed(&host, Section::Pinned),
                [pin("photos"), pin("notes")]
            );
            assert_eq!(
                listed(&host, Section::Custom(1)),
                [pin("music"), pin("work")]
            );
            assert_eq!(
                saved(&host),
                [(1, "Media".to_owned(), vec![uri("music"), uri("work")])]
            );
            let back = ["photos", "notes", "music", "work"].map(pin);
            assert!(
                host.run_until(PATIENCE, |_| bookmarked() == back),
                "{:?}",
                bookmarked()
            );
        },
    );
}
