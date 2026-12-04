// SPDX-License-Identifier: MIT

use rune::{Key, Mods};

use super::{ICONS, LIST, MODULE, alt, ctrl, open_popover, return_on, wait_popover_closed};
use crate::{
    host::offscreen::Offscreen,
    test_support::{
        fixture,
        view::{browser_holds, double_click, hosted_with, idle, open, press, seen, wait},
    },
};

fn first_visit_to_documents(host: &mut Offscreen, folder: &std::path::Path) {
    open(host, LIST, folder);
    double_click(host, LIST, "documents");
    wait(host, LIST, "documents", |seen| seen.entries.len() == 3);
    idle(host);
}

fn choose(host: &mut Offscreen, row: &'static str) {
    open_popover(host);
    return_on(host, row);
    wait_popover_closed(host, row);
    idle(host);
}

fn cursor_alone(host: &Offscreen, name: &str, after: &str) {
    assert_eq!(
        browser_holds(host),
        (Vec::new(), Some(name.to_owned())),
        "{after}"
    );
}

#[test]
fn first_visit_cursor_follows_regroup_ungroup_and_view_switches() {
    let name = "first_visit::first_visit_cursor_follows_regroup_ungroup_and_view_switches";
    hosted_with(MODULE, "list", String::new(), name, |mut host| {
        let folder = fixture();
        first_visit_to_documents(&mut host, folder.path());
        cursor_alone(&host, "notes.txt", "first visit");

        // Regrouping moves first-visit cursor to the first grouped row.
        choose(&mut host, "appearance-group");
        cursor_alone(&host, "spreadsheet.csv", "regroup");

        // Switching views places the first-visit cursor on each view's first row.
        press(&mut host, Key::Command('2'), ctrl());
        wait(&mut host, ICONS, "documents in Icons", |s| {
            s.entries.len() == 3
        });
        idle(&mut host);
        assert_eq!(seen(&host, ICONS).focused.as_deref(), Some("notes.txt"));
        cursor_alone(&host, "notes.txt", "Icons");

        press(&mut host, Key::Command('1'), ctrl());
        cursor_alone(&host, "notes.txt", "Columns");

        press(&mut host, Key::Command('3'), ctrl());
        wait(&mut host, LIST, "documents in List", |s| {
            s.entries.len() == 3
        });
        idle(&mut host);
        cursor_alone(&host, "spreadsheet.csv", "List again");

        // Ungrouping returns cursor to the ungrouped first row, and Down steps from it.
        choose(&mut host, "appearance-group");
        cursor_alone(&host, "notes.txt", "ungroup");
        choose(&mut host, "appearance-list");
        let shown = seen(&host, LIST);
        assert_eq!(shown.focused.as_deref(), Some("notes.txt"));
        assert!(shown.keyboard);
        press(&mut host, Key::Down, Mods::default());
        assert_eq!(browser_holds(&host).1.as_deref(), Some("report.md"));
    });
}

#[test]
fn load_cursor_and_added_entry_above_preserve_cursor_position() {
    let name = "first_visit::load_cursor_and_added_entry_above_preserve_cursor_position";
    hosted_with(MODULE, "list", String::new(), name, |mut host| {
        let folder = fixture();
        first_visit_to_documents(&mut host, folder.path());
        cursor_alone(&host, "notes.txt", "first visit");

        // Adding a file alphabetically above keeps the first-visit cursor on notes.txt.
        let added = folder.path().join("documents").join("a-new.txt");
        std::fs::write(&added, "new\n").expect("write new file");
        wait(&mut host, LIST, "new file listed", |s| s.entries.len() == 4);
        idle(&mut host);
        assert_eq!(seen(&host, LIST).focused.as_deref(), Some("notes.txt"));
        cursor_alone(&host, "notes.txt", "after file added above");

        choose(&mut host, "appearance-group");
        cursor_alone(&host, "spreadsheet.csv", "regroup after added file");

        // Navigating to parent sets a load cursor that persists across regroup and view switch.
        press(&mut host, Key::Up, alt());
        wait(&mut host, LIST, "root again", |s| {
            s.entries.len() == 5 && !s.selected.is_empty()
        });
        idle(&mut host);
        let at_docs = (vec!["documents".to_owned()], Some("documents".to_owned()));
        assert_eq!(browser_holds(&host), at_docs, "parent");

        choose(&mut host, "appearance-group");
        assert_eq!(browser_holds(&host), at_docs, "regroup");
        press(&mut host, Key::Command('2'), ctrl());
        idle(&mut host);
        assert_eq!(browser_holds(&host), at_docs, "Icons");
        assert_eq!(seen(&host, ICONS).focused.as_deref(), Some("documents"));
    });
}
