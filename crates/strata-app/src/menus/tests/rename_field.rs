// SPDX-License-Identifier: MIT

use rune::{Key, KeyEvent, Mods};

use super::{click_element, has_element, listed, right_click_element};
use crate::{
    commands,
    host::offscreen::Offscreen,
    test_support::{PATIENCE, fixture, send_key},
};

fn open_rename_in_view(host: &mut Offscreen, view_command: &str, entry_name: &str) {
    host.runtime().update(move |app, tx| {
        commands::run(app, view_command, commands::On::Focus, tx);
    });
    while host.turn() {}
    let names = [entry_name.to_owned()];
    assert!(
        host.app().browser().select_entries_by_name_at(0, &names),
        "select {entry_name} in {view_command}"
    );
    while host.turn() {}
    host.runtime().update(|app, tx| {
        commands::run(app, "rename", commands::On::Focus, tx);
    });
    assert!(
        host.run_until(PATIENCE, |h| {
            h.app().rename.state.is_open()
                && h.app().rename.state.has_keyboard()
                && has_element(h, "rename-field")
        }),
        "inline rename opened and focused in {view_command}"
    );
}

fn assert_rename_field_menu_open(host: &mut Offscreen, mode: &str) {
    assert!(
        host.runtime().find("field-menu-menu").is_some(),
        "field menu opened on rename field in {mode}"
    );
    assert!(
        !host.app().menu.state.is_open() && host.runtime().find("menu-menu").is_none(),
        "file-row context menu must not open when right-clicking rename field in {mode}"
    );
    assert!(
        host.app().rename.state.is_open(),
        "opening field menu must not blur-commit rename in {mode}"
    );
    for item in [
        "field-menu-item-cut",
        "field-menu-item-copy",
        "field-menu-item-paste",
        "field-menu-item-select-all",
    ] {
        assert!(
            host.runtime().find(item).is_some(),
            "field menu missing {item} in {mode}"
        );
    }
}

fn assert_rename_focused(host: &mut Offscreen, mode: &str, step: &str) {
    assert!(host.runtime().find("field-menu-menu").is_none());
    assert!(host.app().rename.state.is_open(), "{step} in {mode}");
    assert!(host.app().rename.state.has_keyboard(), "{step} in {mode}");
    assert_eq!(
        host.runtime().presented_focus_key(),
        Some("rename-field"),
        "{step} restores focus to rename-field in {mode}"
    );
}

fn exercise_field_menu_actions(
    host: &mut Offscreen,
    board: &rune::clipboard::MemoryClipboard,
    mode: &str,
    name: &str,
) {
    right_click_element(host, "rename-field");
    assert_rename_field_menu_open(host, mode);
    click_element(host, "field-menu-item-select-all");
    assert_rename_focused(host, mode, "Select All");

    send_key(host, KeyEvent::from(Key::ContextMenu));
    host.turn();
    host.turn();
    assert_rename_field_menu_open(host, mode);
    click_element(host, "field-menu-item-copy");
    assert_rename_focused(host, mode, "Copy");
    assert_eq!(board.text().as_deref().map(String::as_str), Some(name));

    send_key(host, KeyEvent::from(Key::ContextMenu));
    host.turn();
    host.turn();
    assert_rename_field_menu_open(host, mode);
    click_element(host, "field-menu-item-cut");
    assert_rename_focused(host, mode, "Cut");
    assert_eq!(host.app().rename.state.edit.text, "");
    assert_eq!(board.text().as_deref().map(String::as_str), Some(name));

    right_click_element(host, "rename-field");
    assert_rename_field_menu_open(host, mode);
    click_element(host, "field-menu-item-paste");
    host.turn();
    assert_rename_focused(host, mode, "Paste");
    assert_eq!(host.app().rename.state.edit.text, name);
}

fn exercise_field_menu_dismissals(host: &mut Offscreen, mode: &str) {
    right_click_element(host, "rename-field");
    assert_rename_field_menu_open(host, mode);
    send_key(host, KeyEvent::from(Key::Escape));
    host.turn();
    host.turn();
    assert_rename_focused(host, mode, "Escape dismissal");

    right_click_element(host, "rename-field");
    assert_rename_field_menu_open(host, mode);
    click_element(host, "header-appearance");
    assert_rename_focused(host, mode, "outside click dismissal");
}

#[test]
fn right_clicking_inline_rename_opens_field_menu_across_views_and_commits_on_real_blur() {
    crate::test_support::in_own_process(
        "menus::tests::rename_field::right_clicking_inline_rename_opens_field_menu_across_views_and_commits_on_real_blur",
        &[],
        || {
            let ui = crate::startup::UiThread::claim().expect("the UI thread");
            let mut host = Offscreen::new(ui, crate::startup::load_settings());
            let board = rune::clipboard::memory();
            host.runtime().use_clipboard(&board);
            let folder = fixture();
            listed(&mut host, folder.path(), 5);

            let mut current = "todo.txt".to_owned();
            for (mode, view_command, next_name) in [
                ("columns", "view-columns", "todo-columns.txt"),
                ("list", "view-list", "todo-list.txt"),
                ("icons", "view-icons", "todo-icons.txt"),
            ] {
                open_rename_in_view(&mut host, view_command, &current);
                exercise_field_menu_actions(&mut host, &board, mode, &current);
                exercise_field_menu_dismissals(&mut host, mode);

                send_key(
                    &mut host,
                    KeyEvent {
                        key: Key::Command('a'),
                        mods: Mods {
                            ctrl: true,
                            cmd: true,
                            ..Mods::default()
                        },
                    },
                );
                for ch in next_name.chars() {
                    host.runtime()
                        .key(KeyEvent::from(Key::Text(ch.to_string())));
                }
                host.turn();
                assert_eq!(host.app().rename.state.edit.text, next_name);

                click_element(&mut host, "header-appearance");
                assert!(
                    host.run_until(PATIENCE, |h| {
                        !h.app().rename.state.is_open() && folder.path().join(next_name).exists()
                    }),
                    "genuine blur commits inline rename to {next_name} in {mode}"
                );
                send_key(&mut host, KeyEvent::from(Key::Escape));
                while host.turn() {}
                current = next_name.to_owned();
            }
        },
    );
}
