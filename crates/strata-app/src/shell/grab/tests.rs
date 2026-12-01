// SPDX-License-Identifier: MIT

use std::{cell::Cell, path::PathBuf, rc::Rc};

use rune::{Key, KeyEvent, Mods};
use strata_components::{collection::pointer::PointerSettings, dialog::CLOSING_SHIELD_KEY};
use strata_fs::app::BrowserEvent;

use crate::{
    App,
    error_dialog::{self, Error},
    host::offscreen::Offscreen,
    test_support::{
        folder_of, send_key,
        view::{Shape, all, hosted_with, open},
    },
};

const LIST: Shape = Shape {
    described: "List view",
    list: "list",
    entry: "list-item",
};

fn has_shield(host: &Offscreen) -> bool {
    host.runtime_ref()
        .elements()
        .iter()
        .any(|el| el.key.as_deref() == Some(CLOSING_SHIELD_KEY))
}

fn double_click(host: &mut Offscreen, (x, y): (f32, f32)) {
    let rt = host.runtime();
    rt.pointer_move(x, y);
    for _ in 0..2 {
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
    }
    let _ = host.step_virtual(0.0);
    while host.turn_virtual_zero() {}
}

#[test]
fn double_click_after_dialog_close_opens_again() {
    hosted_with(
        "shell::grab::tests",
        "list",
        String::new(),
        "double_click_after_dialog_close_opens_again",
        |mut host| {
            let apps = PathBuf::from(std::env::var_os("XDG_DATA_HOME").expect("data"))
                .join("applications");
            let cfg = PathBuf::from(std::env::var_os("XDG_CONFIG_HOME").expect("cfg"));
            std::fs::create_dir_all(&apps).expect("apps");
            std::fs::create_dir_all(&cfg).expect("cfg");
            std::fs::write(
                apps.join("strata-test-noop.desktop"),
                "[Desktop Entry]\nType=Application\nName=Noop\nExec=/bin/true %U\nMimeType=text/plain;\n",
            )
            .expect("desktop");
            std::fs::write(
                cfg.join("mimeapps.list"),
                "[Default Applications]\ntext/plain=strata-test-noop.desktop;\n",
            )
            .expect("mimeapps");

            let folder = folder_of(&["todo.txt"]);
            open(&mut host, LIST, folder.path());
            let opened = Rc::new(Cell::new(0));
            let heard = opened.clone();
            host.app().browser().observe(move |e| {
                if matches!(e, BrowserEvent::OpenRequested { .. }) {
                    heard.set(heard.get() + 1);
                }
            });

            let tree = host.tree();
            let b = &all(&tree, &|n| {
                n["role"] == LIST.entry && n["name"] == "todo.txt"
            })[0]["bounds"];
            #[expect(clippy::cast_possible_truncation, reason = "window points")]
            let todo_at = (
                (b[0].as_f64().unwrap() + b[2].as_f64().unwrap() / 2.0) as f32,
                (b[1].as_f64().unwrap() + b[3].as_f64().unwrap() / 2.0) as f32,
            );
            let t0 = host.runtime_ref().clock;
            double_click(&mut host, todo_at);
            assert_eq!(opened.get(), 1);

            host.runtime().update(|app: &mut App, _| {
                error_dialog::show(app, Error::new("Failed", "Why it failed"));
            });
            let _ = host.step_virtual(0.001);
            send_key(
                &mut host,
                KeyEvent {
                    key: Key::Escape,
                    mods: Mods::default(),
                },
            );
            let _ = host.step_virtual(0.001);

            assert!(has_shield(&host));
            assert!((0..24).any(|_| {
                let _ = host.step_virtual(1.0 / 60.0);
                !has_shield(&host)
            }));
            assert!(
                host.runtime_ref().clock - t0
                    < PointerSettings::default().double_click.as_secs_f64()
            );

            double_click(&mut host, todo_at);
            assert_eq!(opened.get(), 2);
        },
    );
}
