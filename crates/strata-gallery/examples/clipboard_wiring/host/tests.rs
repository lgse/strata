// SPDX-License-Identifier: MIT

use std::path::PathBuf;

use rune::{Env, Key, KeyEvent, Mods, Runtime};
use strata_components::collection::element::row_key;

use super::*;
use crate::adapter::FileClipboard;
use crate::take_logged;

#[test]
fn clipboard_keys_and_paste_destination() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target/tmp/x3-host/host");
    let _ = std::fs::remove_dir_all(&root);
    for d in ["Documents/Reports", "Music"] {
        std::fs::create_dir_all(root.join(d)).expect("ok");
    }
    for f in ["notes.txt", "todo.txt"] {
        std::fs::write(root.join(f), "x").expect("ok");
    }
    let root = root.canonicalize().expect("ok");
    let clip = FileClipboard::new(|w: &mut Win| &mut w.clip);
    let mut rt = Runtime::new(
        Win::new(root.clone(), true, clip),
        view,
        (900.0, 600.0),
        Env::new(false, 1.0),
    );
    rt.on_key = Some(on_key);
    rt.poll = Some(poll);
    rt.frame(0.0);

    let id = rt.state.ids.of(&root.join("notes.txt"));
    let r = rt
        .elements()
        .into_iter()
        .find(|e| e.key.as_deref() == Some(row_key(id).as_str()))
        .expect("ok")
        .rect;
    rt.pointer_down(r[0] + r[2] / 2.0, r[1] + r[3] / 2.0);
    rt.pointer_up(r[0] + r[2] / 2.0, r[1] + r[3] / 2.0);
    rt.frame(0.1);
    assert!(
        rt.elements()
            .iter()
            .any(|e| e.focused && e.path.contains(SCOPE))
    );
    take_logged();

    let ctrl = Mods {
        ctrl: true,
        cmd: true,
        ..Mods::default()
    };
    for (c, ev) in [
        ('c', "copy-error"),
        ('x', "copy-error"),
        ('v', "paste-error"),
    ] {
        rt.key(KeyEvent {
            key: Key::Command(c),
            mods: ctrl,
        });
        rt.frame(0.1);
        assert!(take_logged().iter().any(|l| l["ev"] == ev));
    }

    rt.state.select(&["Documents".into()]);
    assert_eq!(rt.state.paste_destination(), root.join("Documents"));
    rt.state.select(&["Documents".into(), "Music".into()]);
    assert_eq!(rt.state.paste_destination(), root);
    rt.update(|w, tx| {
        w.open(&w.root.join("Documents"), tx);
    });
    rt.key(KeyEvent {
        key: Key::Up,
        mods: Mods {
            alt: true,
            ..Mods::default()
        },
    });
    rt.frame(0.1);
    assert_eq!(
        (&rt.state.folder, rt.state.paste_destination()),
        (&root, root.clone())
    );
}
