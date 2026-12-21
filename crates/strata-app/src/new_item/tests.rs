// SPDX-License-Identifier: MIT

use std::path::Path;

use rune::{Key, KeyEvent, Mods};
use strata_core::model::Location;

use crate::{
    App,
    commands::{On, Outcome, run},
    host::offscreen::Offscreen,
    test_support::{
        PATIENCE, fixture, hosted,
        view::{field, idle, press},
    },
};

fn focused_field(host: &Offscreen) -> Option<String> {
    field(host).and_then(|(v, focused)| focused.then_some(v))
}

fn type_text(host: &mut Offscreen, text: &str) {
    for ch in text.chars() {
        host.runtime().key(KeyEvent {
            key: Key::Text(ch.to_string()),
            mods: Mods::default(),
        });
    }
    idle(host);
}

fn name_it(host: &mut Offscreen, proposed: &str, name: &str) {
    assert!(
        host.run_until(PATIENCE, |h| focused_field(h).as_deref() == Some(proposed)),
        "expected focused field {proposed:?}, got {:?}",
        focused_field(host)
    );
    idle(host);
    type_text(host, name);
    assert!(
        host.run_until(PATIENCE, |h| focused_field(h).as_deref() == Some(name)),
        "expected typed field {name:?}, got {:?}",
        focused_field(host)
    );
    press(host, Key::Enter, Mods::default());
}

fn wait_disk(host: &mut Offscreen, path: &Path, exists: bool) {
    assert!(host.run_until(PATIENCE, |_| path.exists() == exists));
}

fn settled(host: &Offscreen) -> bool {
    !host.app().browser().has_foreground_operation() && !host.app().rename.holds_freshness()
}

fn wait_group_undone(host: &mut Offscreen, root: &Path, folder: &str) {
    let gone = Location::local(root.join(folder));
    wait_disk(host, &root.join("readme.md"), true);
    wait_disk(host, &root.join("todo.txt"), true);
    wait_disk(host, &root.join(folder), false);
    assert!(host.run_until(PATIENCE, |h| {
        settled(h)
            && !listed(h, folder)
            && listed(h, "readme.md")
            && listed(h, "todo.txt")
            && h.app().browser().location_at(1).as_ref() != Some(&gone)
    }));
    idle(host);
}

fn listed(host: &Offscreen, name: &str) -> bool {
    let b = host.app().browser();
    b.column_snapshot(0)
        .filter(|s| !s.loading)
        .and_then(|s| b.with_entries(0, 0..s.count, |e| e.iter().any(|x| x.display_name == name)))
        .unwrap_or(false)
}

fn select(host: &mut Offscreen, names: &[&str]) {
    let owned: Vec<_> = names.iter().map(|n| (*n).to_owned()).collect();
    host.runtime().update(|app: &mut App, tx| {
        assert!(app.browser.select_entries_by_name_at(0, &owned));
        crate::shell::settle(app, tx);
    });
    idle(host);
}

#[test]
fn new_folder_trailing_slash_competing_rename_and_group_undo() {
    hosted(
        "new_item::tests",
        "new_folder_trailing_slash_competing_rename_and_group_undo",
        test_new_items,
    );
}

fn test_new_items(mut host: Offscreen) {
    let folder = fixture();
    let root = folder.path();
    host.app().open(Location::local(root));
    assert!(host.run_until(PATIENCE, |h| {
        h.app().browser().column_entry_counts(0).is_some()
    }));
    idle(&mut host);

    let plain = Mods::default();
    let ctrl = Mods {
        ctrl: true,
        cmd: true,
        ..plain
    };
    let ctrl_alt = Mods { alt: true, ..ctrl };

    // Load cursor only -> Ctrl+Alt+N creates empty new folder without moving files.
    assert!(host.app().browser().selection_is_load_cursor());
    press(&mut host, Key::Command('n'), ctrl_alt);
    assert!(host.run_until(PATIENCE, |h| focused_field(h).as_deref()
        == Some("new folder")));
    assert!(root.join("readme.md").is_file() && root.join("todo.txt").is_file());
    press(&mut host, Key::Escape, plain);
    press(&mut host, Key::Command('z'), ctrl);
    let empty_new_folder = Location::local(root.join("new folder"));
    assert!(host.run_until(PATIENCE, |h| {
        !root.join("new folder").exists()
            && settled(h)
            && !listed(h, "new folder")
            && h.app().browser().location_at(1).as_ref() != Some(&empty_new_folder)
    }));
    idle(&mut host);

    // Grouping selected items + naming collapses into one undo step.
    select(&mut host, &["readme.md", "todo.txt"]);
    press(&mut host, Key::Command('n'), ctrl_alt);
    name_it(&mut host, "new folder", "grouped");
    wait_disk(&mut host, &root.join("grouped/readme.md"), true);
    assert!(host.run_until(PATIENCE, |h| settled(h) && listed(h, "grouped")));
    idle(&mut host);
    press(&mut host, Key::Command('z'), ctrl);
    wait_group_undone(&mut host, root, "grouped");
    assert!(host.run_until(PATIENCE, |h| {
        crate::test_support::view::drawn(h).contains(&"readme.md".into())
    }));
    idle(&mut host);

    // Colliding/abandoned group naming keeps later rename as a separate undo step.
    select(&mut host, &["readme.md", "todo.txt"]);
    let id = crate::shell::id_of(host.app(), &Location::local(root.join("readme.md")));
    host.runtime()
        .update(move |app, tx| assert_eq!(run(app, "group", On::Row((0, id)), tx), Outcome::Ran));
    name_it(&mut host, "new folder", "archive");
    assert!(host.run_until(PATIENCE, |h| {
        crate::error_dialog::shown_details(h.app()).is_some()
    }));
    press(&mut host, Key::Escape, plain);
    assert!(host.run_until(PATIENCE, |h| {
        crate::error_dialog::shown_details(h.app()).is_none() && settled(h)
    }));
    select(&mut host, &["new folder"]);
    press(&mut host, Key::Function(2), plain);
    name_it(&mut host, "new folder", "later");
    assert!(host.run_until(PATIENCE, |h| {
        root.join("later/readme.md").is_file() && settled(h) && listed(h, "later")
    }));
    idle(&mut host);
    press(&mut host, Key::Command('z'), ctrl);
    assert!(host.run_until(PATIENCE, |h| {
        root.join("new folder/readme.md").is_file()
            && !root.join("later").exists()
            && settled(h)
            && listed(h, "new folder")
    }));
    idle(&mut host);
    press(&mut host, Key::Command('z'), ctrl);
    wait_group_undone(&mut host, root, "new folder");

    // new-file with trailing slash -> folder; competing rename yields pending new-folder naming.
    host.runtime()
        .update(|app, tx| assert_eq!(run(app, "new-file", On::Column(0), tx), Outcome::Ran));
    name_it(&mut host, "new file", "docs/");
    wait_disk(&mut host, &root.join("docs"), true);
    assert!(root.join("docs").is_dir());
    assert!(host.run_until(PATIENCE, |h| {
        !root.join("new file").exists() && settled(h) && listed(h, "docs")
    }));
    idle(&mut host);

    let archive = Location::local(root.join("archive"));
    host.runtime().update(|app, tx| {
        assert_eq!(run(app, "new-folder", On::Focus, tx), Outcome::Ran);
        assert_eq!(
            run(
                app,
                "rename",
                On::Row((0, crate::shell::id_of(app, &archive))),
                tx
            ),
            Outcome::Ran
        );
    });
    assert!(host.run_until(PATIENCE, |h| focused_field(h).as_deref() == Some("archive")));
    idle(&mut host);
    press(&mut host, Key::End, plain);
    type_text(&mut host, ".kept");
    wait_disk(&mut host, &root.join("new folder"), true);
    assert!(host.run_until(PATIENCE, |h| {
        listed(h, "new folder") && h.app().new_item.pending.is_none()
    }));
    idle(&mut host);
    assert!(
        focused_field(&host).as_deref() == Some("archive.kept")
            && host.app().new_item.pending.is_none()
    );
    press(&mut host, Key::Enter, plain);
    wait_disk(&mut host, &root.join("archive.kept"), true);
}
