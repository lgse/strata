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

const MODULE: &str = "shell::grab::tests";

const LIST: Shape = Shape {
    described: "List view",
    list: "list",
    entry: "list-item",
};

fn has_closing_shield(host: &Offscreen) -> bool {
    host.runtime_ref()
        .elements()
        .iter()
        .any(|el| el.key.as_deref() == Some(CLOSING_SHIELD_KEY))
}

fn wait_for_closing_shield_to_clear(host: &mut Offscreen) {
    assert!(
        has_closing_shield(host),
        "closing shield mounts while the dismissed dialog fades out"
    );
    for _ in 0..24 {
        let _ = host.step_virtual(1.0 / 60.0);
        if !has_closing_shield(host) {
            return;
        }
    }
    panic!("closing shield did not unmount after the dialog exit fade");
}

fn entry_center(host: &Offscreen, name: &str) -> (f32, f32) {
    let tree = host.tree();
    let entries = all(&tree, &|node| {
        node["role"] == LIST.entry && node["name"] == name
    });
    let bounds = &entries.first().expect("the entry")["bounds"];
    let at = |index: usize| bounds[index].as_f64().expect("a bound");
    #[expect(clippy::cast_possible_truncation, reason = "window points")]
    ((at(0) + at(2) / 2.0) as f32, (at(1) + at(3) / 2.0) as f32)
}

fn double_click_at(host: &mut Offscreen, (x, y): (f32, f32)) {
    let runtime = host.runtime();
    runtime.pointer_move(x, y);
    for _ in 0..2 {
        runtime.pointer_down(x, y);
        runtime.pointer_up(x, y);
    }
    let _ = host.step_virtual(0.0);
    while host.turn_virtual_zero() {}
}

fn register_noop_text_handler() {
    let data = PathBuf::from(std::env::var_os("XDG_DATA_HOME").expect("XDG_DATA_HOME"));
    let config = PathBuf::from(std::env::var_os("XDG_CONFIG_HOME").expect("XDG_CONFIG_HOME"));
    let apps = data.join("applications");
    std::fs::create_dir_all(&apps).expect("applications dir");
    std::fs::create_dir_all(&config).expect("config dir");
    std::fs::write(
        apps.join("strata-test-noop.desktop"),
        "[Desktop Entry]\nType=Application\nName=Noop\nExec=/bin/true %U\nMimeType=text/plain;\n",
    )
    .expect("desktop file");
    std::fs::write(
        config.join("mimeapps.list"),
        "[Default Applications]\ntext/plain=strata-test-noop.desktop;\n",
    )
    .expect("mimeapps.list");
}

#[test]
fn a_double_click_after_a_dialog_closes_opens_again() {
    hosted_with(
        MODULE,
        "list",
        String::new(),
        "a_double_click_after_a_dialog_closes_opens_again",
        |mut host| {
            register_noop_text_handler();
            let folder = folder_of(&["todo.txt"]);
            open(&mut host, LIST, folder.path());
            let opened = Rc::new(Cell::new(0));
            let heard = opened.clone();
            host.app().browser().observe(move |event| {
                if matches!(event, BrowserEvent::OpenRequested { .. }) {
                    heard.set(heard.get() + 1);
                }
            });

            let todo_at = entry_center(&host, "todo.txt");
            let first_click_at = host.runtime_ref().clock;
            double_click_at(&mut host, todo_at);
            assert_eq!(opened.get(), 1, "the first double click opens todo.txt");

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

            // Advance virtual time past the dialog closing shield's ~310 ms exit fade while
            // staying inside the 400 ms double-click interval so this still verifies that the
            // modal broke the prior click run.
            wait_for_closing_shield_to_clear(&mut host);
            let elapsed = host.runtime_ref().clock - first_click_at;
            let double_click_window = PointerSettings::default().double_click.as_secs_f64();
            assert!(
                elapsed < double_click_window,
                "second double click must land within the {double_click_window:.3} s double-click interval (elapsed {elapsed:.3} s)"
            );

            double_click_at(&mut host, todo_at);
            assert_eq!(opened.get(), 2, "the second double click opens it again");
        },
    );
}
