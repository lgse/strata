// SPDX-License-Identifier: MIT

use std::path::Path;

use rune::{Key, KeyEvent, Mods};

use super::{
    Seen, assert_browser_agrees, click, find, fixture, folder_name, host_listed, hosted, idle,
    open, press, rest, seen, text, wait,
};
use crate::{
    App,
    host::offscreen::Offscreen,
    test_support::{PATIENCE, send_key},
};

#[derive(Clone, Debug, PartialEq, Eq)]
struct Field {
    text: String,
    desc: String,
    focused: bool,
    invalid: bool,
    sel: Option<(u64, u64)>,
}

fn field(host: &Offscreen) -> Option<Field> {
    let tree = host.tree();
    let n = *find(&tree, &|n| n["role"] == "text-input").first()?;
    let has = |s: &str| {
        n["states"]
            .as_array()
            .is_some_and(|st| st.iter().any(|h| h == s))
    };
    Some(Field {
        text: text(n, "value"),
        desc: text(n, "description"),
        focused: has("focused"),
        invalid: has("invalid"),
        sel: n["selection"][1].as_u64().zip(n["selection"][3].as_u64()),
    })
}
fn wait_field(host: &mut Offscreen, wanted: &str) -> Field {
    assert!(host.run_until(PATIENCE, |h| {
        field(h).is_some_and(|f| f.focused && f.text == wanted)
    }));
    idle(host);
    field(host).expect("field")
}
fn wait_no_field(host: &mut Offscreen) {
    assert!(host.run_until(PATIENCE, |h| field(h).is_none()));
    idle(host);
}
fn type_text(host: &mut Offscreen, s: &str) {
    for ch in s.chars() {
        host.runtime().key(KeyEvent {
            key: Key::Text(ch.to_string()),
            mods: Mods::default(),
        });
    }
    idle(host);
}
fn retype(host: &mut Offscreen, from: &str, typed: &str) {
    press(host, "F2");
    wait_field(host, from);
    send_key(
        host,
        KeyEvent {
            key: Key::Command('a'),
            mods: Mods {
                ctrl: true,
                cmd: true,
                ..Mods::default()
            },
        },
    );
    idle(host);
    type_text(host, typed);
    wait_field(host, typed);
}
fn open_on(host: &mut Offscreen, folder: &Path, name: &str) -> String {
    open(host, folder);
    press(host, "End");
    for _ in 0..8 {
        if seen(host).focused.as_deref() == Some(name) {
            break;
        }
        press(host, "Up");
    }
    assert_eq!(seen(host).focused.as_deref(), Some(name));
    rest(host);
    folder_name(folder)
}
fn tab_tree() -> tempfile::TempDir {
    let dir = tempfile::tempdir().expect("dir");
    for (n, inside) in [
        ("delta", Some("in-delta.txt")),
        ("epsilon", Some("in-epsilon.txt")),
        ("notes", None),
    ] {
        std::fs::create_dir(dir.path().join(n)).expect("mkdir");
        if let Some(f) = inside {
            std::fs::write(dir.path().join(n).join(f), n).expect("w");
        }
    }
    for f in ["alpha.txt", "beta.txt"] {
        std::fs::write(dir.path().join(f), f).expect("w");
    }
    dir
}

#[test]
fn columns_rename_validation_shortcuts_draft_paths_tab_and_mirror_off() {
    hosted(
        "rename::columns_rename_validation_shortcuts_draft_paths_tab_and_mirror_off",
        |mut host| {
            // 1) Refused names show inline errors; shortcuts wait while editing; stem selection & draft survive disk+refresh.
            let folder = fixture();
            let root = open_on(&mut host, folder.path(), "todo.txt");
            for (typed, msg) in [
                ("bad//name", "Enter a name"),
                ("..", "That name is reserved"),
            ] {
                retype(&mut host, "todo.txt", typed);
                let f = field(&host).expect("open");
                assert!(f.focused && f.invalid && f.desc == msg, "{typed}: {f:?}");
                press(&mut host, "Return");
                wait_no_field(&mut host);
                assert_eq!(seen(&host).focused.as_deref(), Some("todo.txt"));
            }
            press(&mut host, "F2");
            assert_eq!(wait_field(&mut host, "todo.txt").sel, Some((0, 4)));
            type_text(&mut host, "dra");
            let draft = wait_field(&mut host, "dra.txt");
            let copied = host.app().rows_copied();
            for key in ["F5", "ctrl+period", "alt+Up"] {
                press(&mut host, key);
                let h = field(&host).expect("open");
                assert!(
                    h.focused && h.text == draft.text && host.app().rows_copied() == copied,
                    "{key}"
                );
            }
            std::fs::write(folder.path().join("aaa.txt"), "new").expect("w");
            wait(&mut host, "aaa.txt", |s: &Seen| {
                s.panes[0].names().contains(&"aaa.txt")
            });
            let b = host.app().browser().clone();
            let req0 = b.column_request_id(0);
            b.refresh_operation_columns(&[0]);
            assert!(host.run_until(PATIENCE, |_| b.column_request_id(0) != req0
                && b.column_snapshot(0).is_some_and(|c| !c.loading)));
            rest(&mut host);
            let kept = field(&host).expect("kept");
            assert!(kept.focused && kept.text == draft.text);
            press(&mut host, "Return");
            wait_no_field(&mut host);
            let ren = wait(&mut host, "dra", |s: &Seen| {
                s.panes[0].names().contains(&"dra.txt") && !s.panes[0].names().contains(&"todo.txt")
            });
            assert!(
                ren.focused.as_deref() == Some("dra.txt")
                    && ren.pane(&root).unwrap().selected() == ["dra.txt"]
            );

            // 2) Rename inside range preserves range & anchor; typed paths move into subfolder & parent.
            let folder = fixture();
            let root = open_on(&mut host, folder.path(), "pictures");
            press(&mut host, "shift+Down");
            press(&mut host, "shift+Down");
            retype(&mut host, "todo.txt", "zz.txt");
            press(&mut host, "Return");
            wait_no_field(&mut host);
            let rr = wait(&mut host, "zz", |s: &Seen| {
                s.focused.as_deref() == Some("zz.txt")
            });
            assert_eq!(rr.panes[0].selected(), ["pictures", "readme.md", "zz.txt"]);
            press(&mut host, "shift+Up");
            assert_eq!(seen(&host).panes[0].selected(), ["pictures", "readme.md"]);

            press(&mut host, "Up");
            retype(&mut host, "pictures", "notes/pictures");
            press(&mut host, "Return");
            wait_no_field(&mut host);
            wait(&mut host, "notes", |s: &Seen| {
                s.focused.as_deref() == Some("notes")
            });
            assert!(folder.path().join("notes/pictures").exists());
            click(&mut host, &root, "documents");
            wait(&mut host, "docs", |s: &Seen| {
                host_listed(s, "documents") && s.directory.as_deref() == Some("documents")
            });
            click(&mut host, "documents", "notes.txt");
            wait(&mut host, "notes.txt", |s: &Seen| {
                s.focused.as_deref() == Some("notes.txt")
            });
            retype(&mut host, "notes.txt", "../notes.txt");
            press(&mut host, "Return");
            wait_no_field(&mut host);
            wait(&mut host, "up", |s: &Seen| {
                s.focused.as_deref() == Some("notes.txt")
                    && s.directory.as_deref() == Some(root.as_str())
            });
            assert!(folder.path().join("notes.txt").exists());

            // 3) Tab / Shift+Tab renames mirrored folder; mirror-off keeps renamed pane.
            let tdir = tab_tree();
            let troot = open_on(&mut host, tdir.path(), "delta");
            wait(&mut host, "delta pane", |s: &Seen| {
                s.pane_names() == [troot.as_str(), "delta"]
            });
            press(&mut host, "F2");
            wait_field(&mut host, "delta");
            type_text(&mut host, "d2");
            press(&mut host, "Tab");
            wait_field(&mut host, "epsilon");
            wait(&mut host, "d2", |s: &Seen| {
                s.panes[0].names().contains(&"d2") && s.pane_names() == [troot.as_str(), "epsilon"]
            });
            type_text(&mut host, "e2");
            super::send(&mut host, "shift+Tab");
            idle(&mut host);
            wait_field(&mut host, "d2");
            wait(&mut host, "e2", |s: &Seen| {
                s.panes[0].names().contains(&"e2") && s.pane_names() == [troot.as_str(), "d2"]
            });
            press(&mut host, "Escape");
            wait_no_field(&mut host);
            assert!(tdir.path().join("d2").exists() && tdir.path().join("e2").exists());

            host.runtime().update(|a: &mut App, _| {
                crate::shell::saved(a).change(|s| s.columns_mirror_selection = false);
                a.columns
                    .refresh_mirror_preferences(crate::shell::preferences(a));
            });
            idle(&mut host);
            let tdir2 = tab_tree();
            let troot2 = folder_name(tdir2.path());
            open(&mut host, tdir2.path());
            click(&mut host, &troot2, "delta");
            wait(&mut host, "delta", |s: &Seen| {
                host_listed(s, "delta") && s.directory.as_deref() == Some("delta")
            });
            press(&mut host, "Left");
            wait(&mut host, "cursor delta", |s: &Seen| {
                s.focused.as_deref() == Some("delta")
            });
            press(&mut host, "F2");
            wait_field(&mut host, "delta");
            type_text(&mut host, "d2");
            press(&mut host, "Tab");
            wait_field(&mut host, "epsilon");
            let followed = wait(&mut host, "d2 pane", |s| {
                s.pane_names() == [troot2.as_str(), "d2"] && host_listed(s, "d2")
            });
            assert_eq!(followed.panes[1].names(), ["in-delta.txt"]);
            assert_browser_agrees(&host, "Tab no mirror");
        },
    );
}
