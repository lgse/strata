// SPDX-License-Identifier: MIT

use std::path::Path;

use rune::{Key, KeyEvent, Mods};
use strata_core::model::Location;

use super::{browser_holds, folder_name, hosted, idle, open, press, rest, wait};
use crate::{
    App,
    host::offscreen::Offscreen,
    test_support::{PATIENCE, fixture, send_key},
};

fn drop_move(host: &mut Offscreen, root: &Path, entry: &str, folder: &str) {
    let (from, into) = (root.join(entry), root.join(folder));
    let arrived = into.join(entry);
    host.runtime().update(move |app: &mut App, _| {
        let sources = vec![Location::local(&from)];
        crate::transfer::start_drop_transfer(app, Location::local(&into), sources, true);
    });
    assert!(
        host.run_until(PATIENCE, |_| arrived.exists()),
        "{entry} moved into {folder}"
    );
}

fn assert_kept_neighbour(host: &Offscreen, pane_name: &str, neighbour: &str) {
    let seen = super::seen(host);
    assert_eq!(seen.focused.as_deref(), Some(neighbour), "{seen:#?}");
    assert!(
        seen.pane(pane_name)
            .is_some_and(|pane| pane.selected().is_empty()),
        "nothing selected: {seen:#?}"
    );
    assert_eq!(browser_holds(host, 0), (Vec::new(), None));
}

#[test]
fn a_move_out_leaves_the_keyboard_on_the_neighbour_and_opens_no_folder() {
    hosted(
        "moved::a_move_out_leaves_the_keyboard_on_the_neighbour_and_opens_no_folder",
        |mut host| {
            let folder = tempfile::tempdir().expect("folder");
            let root = folder.path().to_owned();
            for name in ["alpha", "beta"] {
                std::fs::create_dir(root.join(name)).expect("folder");
            }
            std::fs::write(root.join("zeta.txt"), "zeta\n").expect("file");
            let name = folder_name(&root);
            open(&mut host, &root);
            press(&mut host, "End");
            wait(&mut host, "zeta.txt under the keyboard", |seen| {
                seen.focused.as_deref() == Some("zeta.txt")
            });

            drop_move(&mut host, &root, "zeta.txt", "alpha");
            wait(&mut host, "the keyboard on beta", |seen| {
                seen.focused.as_deref() == Some("beta")
            });
            rest(&mut host);
            assert_kept_neighbour(&host, &name, "beta");
            assert_eq!(
                super::seen(&host).pane_names(),
                [name.as_str()],
                "beta's column stays closed"
            );

            host.modifiers(Mods::default());
            press(&mut host, "Up");
            let seen = wait(&mut host, "Up to go on from beta", |seen| {
                seen.focused.as_deref() == Some("alpha")
            });
            assert_eq!(
                seen.pane(&name).map(|pane| pane.selected()),
                Some(vec!["alpha"])
            );
            idle(&mut host);
            let holds = (vec!["alpha".to_owned()], Some("alpha".to_owned()));
            assert_eq!(browser_holds(&host, 0), holds);
        },
    );
}

#[test]
fn an_undone_move_out_leaves_the_keyboard_on_the_neighbour() {
    hosted(
        "moved::an_undone_move_out_leaves_the_keyboard_on_the_neighbour",
        |mut host| {
            let folder = fixture();
            let root = folder.path().to_owned();
            let name = folder_name(&root);
            open(&mut host, &root);
            press(&mut host, "End");
            press(&mut host, "Up");
            wait(&mut host, "readme.md under the keyboard", |seen| {
                seen.focused.as_deref() == Some("readme.md")
            });

            drop_move(&mut host, &root, "readme.md", "archive");
            wait(&mut host, "the keyboard on todo.txt", |seen| {
                seen.focused.as_deref() == Some("todo.txt")
            });
            assert_kept_neighbour(&host, &name, "todo.txt");

            let ctrl = Mods {
                ctrl: true,
                cmd: true,
                ..Mods::default()
            };
            send_key(
                &mut host,
                KeyEvent {
                    key: Key::Command('z'),
                    mods: ctrl,
                },
            );
            assert!(
                host.run_until(PATIENCE, |_| root.join("readme.md").exists()),
                "undo moved readme.md back"
            );
            wait(&mut host, "readme.md listed again", |seen| {
                seen.pane(&name)
                    .is_some_and(|pane| pane.names().contains(&"readme.md"))
            });
            rest(&mut host);
            assert_kept_neighbour(&host, &name, "todo.txt");

            // A subsequent refresh/settle pass must still keep focus on the neighbour.
            press(&mut host, "F5");
            rest(&mut host);
            assert_kept_neighbour(&host, &name, "todo.txt");

            assert_keyboard_navigation(&mut host, &name);
        },
    );
}

fn assert_keyboard_navigation(host: &mut Offscreen, pane_name: &str) {
    host.modifiers(Mods::default());
    press(host, "Up");
    let seen = wait(host, "Up to move to readme.md", |seen| {
        seen.focused.as_deref() == Some("readme.md")
    });
    assert_eq!(
        seen.pane(pane_name).map(|pane| pane.selected()),
        Some(vec!["readme.md"])
    );
    press(host, "Down");
    let seen = wait(host, "Down to move back to todo.txt", |seen| {
        seen.focused.as_deref() == Some("todo.txt")
    });
    assert_eq!(
        seen.pane(pane_name).map(|pane| pane.selected()),
        Some(vec!["todo.txt"])
    );
    press(host, "Home");
    wait(host, "Home to move to archive", |seen| {
        seen.focused.as_deref() == Some("archive")
    });
    press(host, "Return");
    wait(host, "Return to open archive", |seen| {
        seen.pane("archive").is_some()
    });
}
