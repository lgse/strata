// SPDX-License-Identifier: MIT

use std::path::Path;

use rune::{Key, Mods};

use super::{FIXTURE, LIST, MODULE};
use crate::{
    host::offscreen::Offscreen,
    test_support::{
        PATIENCE, fixture, folder_of,
        view::{
            Shape, all, assert_browser_agrees, browser_holds, field, hosted_in, idle, open, press,
            right_click, seen, shift, text, wait,
        },
    },
};

fn type_text(host: &mut Offscreen, typed: &str) {
    for ch in typed.chars() {
        press(host, Key::Text(ch.to_string()), Mods::default());
    }
}
fn rename_field(host: &Offscreen) -> Option<String> {
    let tree = host.tree();
    let fields = all(&tree, &|n| {
        n["role"] == "text-input" && n["name"] == "Rename"
    });
    Some(text(fields.first()?, "value"))
}
fn walkdir_has(folder: &Path, name: &str) -> bool {
    std::fs::read_dir(folder).ok().is_some_and(|entries| {
        entries
            .filter_map(Result::ok)
            .any(|e| e.file_name() == name || (e.path().is_dir() && walkdir_has(&e.path(), name)))
    })
}
fn shift_click(host: &mut Offscreen, shape: Shape, name: &str) {
    let tree = host.tree();
    let b = &all(&tree, &|n| n["role"] == shape.entry && n["name"] == name)[0]["bounds"];
    #[expect(clippy::cast_possible_truncation, reason = "window points")]
    let (x, y) = (
        (b[0].as_f64().unwrap() + b[2].as_f64().unwrap() / 2.0) as f32,
        (b[1].as_f64().unwrap() + b[3].as_f64().unwrap() / 2.0) as f32,
    );
    host.modifiers(shift());
    host.runtime().pointer_move(x, y);
    host.runtime().pointer_down(x, y);
    host.turn();
    host.runtime().pointer_up(x, y);
    host.modifiers(Mods::default());
    idle(host);
}

#[test]
fn single_pane_filter_lifecycle() {
    hosted_in(
        MODULE,
        "list",
        "filter::single_pane_filter_lifecycle",
        |mut host| {
            let ctrl = Mods {
                ctrl: true,
                ..Mods::default()
            };
            let folder = fixture();
            open(&mut host, LIST, folder.path());

            // 1) Ctrl+F shows Search results, preserves selection, Down/Up move focus, Escape restores.
            press(&mut host, Key::End, Mods::default());
            press(&mut host, Key::Text("f".into()), ctrl);
            type_text(&mut host, "photo");
            let shown = wait(&mut host, LIST, "photo", |s| s.names() == ["photo.txt"]);
            assert_eq!(
                shown.list.as_ref().map(|[n, _]| n.as_str()),
                Some("Search results")
            );
            assert_eq!(
                all(&host.tree(), &|n| n["role"] == "text-input"
                    && n["name"] == "Filter list (Ctrl+F)")
                .len(),
                1
            );
            assert_eq!(browser_holds(&host).0, ["todo.txt"]);

            press(&mut host, Key::Down, Mods::default());
            let landed = wait(&mut host, LIST, "result focus", |s| {
                s.keyboard && s.focused.as_deref() == Some("photo.txt")
            });
            assert!(
                landed.selected == ["photo.txt"] && field(&host) == Some(("photo".into(), false))
            );
            press(&mut host, Key::Up, Mods::default());
            assert!(host.run_until(PATIENCE, |h| field(h) == Some(("photo".into(), true))));

            press(&mut host, Key::Down, Mods::default());
            wait(&mut host, LIST, "refocus", |s| {
                s.keyboard && s.focused.as_deref() == Some("photo.txt")
            });
            press(&mut host, Key::Escape, Mods::default());
            let back = wait(&mut host, LIST, "listing back", |s| {
                s.names() == FIXTURE && s.keyboard
            });
            assert!(back.selected == ["todo.txt"] && field(&host).is_none());
            assert_browser_agrees(&host, LIST, "Escape");

            // 2) F2 + Shift+Tab renames result on disk without changing underlying browser selection.
            press(&mut host, Key::Home, Mods::default());
            let before = browser_holds(&host).0;
            assert_eq!(before, ["archive"]);
            press(&mut host, Key::Text("f".into()), ctrl);
            type_text(&mut host, "t");
            wait(&mut host, LIST, "results", |s| {
                s.list.as_ref().is_some_and(|[n, _]| n == "Search results") && s.names().len() > 2
            });
            press(&mut host, Key::Down, Mods::default());
            let first = seen(&host, LIST).focused.expect("first");
            press(&mut host, Key::Function(2), Mods::default());
            assert!(host.run_until(PATIENCE, |h| rename_field(h).as_deref()
                == Some(first.as_str())));
            press(&mut host, Key::End, Mods::default());
            type_text(&mut host, "x");
            press(&mut host, Key::Tab, shift());
            let renamed = format!("{first}x");
            assert!(host.run_until(PATIENCE, |_| walkdir_has(folder.path(), &renamed)));
            let after = wait(&mut host, LIST, "renamed", |s| {
                s.names().contains(&renamed.as_str())
            });
            assert!(
                after.focused.as_deref() == Some(renamed.as_str()) && after.selected == [renamed]
            );
            idle(&mut host);
            assert_eq!(browser_holds(&host).0, before);
            press(&mut host, Key::Escape, Mods::default());

            // 3) Right-click on result leaves no range anchor; directory commands stand back while results focused.
            let flat = folder_of(&["a1.txt", "a2.txt", "a3.txt", "a4.txt", "b.md"]);
            open(&mut host, LIST, flat.path());
            press(&mut host, Key::Text("f".into()), ctrl);
            type_text(&mut host, "a");
            wait(&mut host, LIST, "four", |s| s.names().len() == 4);
            assert_eq!(
                right_click(&mut host, LIST, "a1.txt").as_deref(),
                Some("a1.txt")
            );
            press(&mut host, Key::Escape, Mods::default());
            shift_click(&mut host, LIST, "a3.txt");
            assert_eq!(seen(&host, LIST).selected, ["a3.txt"]);
            shift_click(&mut host, LIST, "a1.txt");
            assert_eq!(seen(&host, LIST).selected, ["a1.txt"]);

            let hidden = host.app().browser().preferences().show_hidden;
            press(&mut host, Key::Text(".".into()), ctrl);
            press(&mut host, Key::Backspace, Mods::default());
            press(
                &mut host,
                Key::Up,
                Mods {
                    alt: true,
                    ..Mods::default()
                },
            );
            assert!(
                host.app().browser().preferences().show_hidden == hidden
                    && host.app().browser().active_location()
                        == Some(strata_core::model::Location::local(flat.path()))
            );
        },
    );
}
