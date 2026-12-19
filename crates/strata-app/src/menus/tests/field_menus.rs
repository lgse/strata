// SPDX-License-Identifier: MIT

use rune::{Key, KeyEvent, Mods, clipboard::MemoryClipboard};
use strata_core::model::Location;

use super::{click, el_text, focus_key, run_cmd, send_esc, type_str, wait_el};
use crate::{
    host::offscreen::Offscreen,
    shell,
    test_support::{PATIENCE, fixture, hosted, send_key},
};

fn shift_f10() -> KeyEvent {
    KeyEvent {
        key: Key::Function(10),
        mods: Mods {
            shift: true,
            ..Mods::default()
        },
    }
}

fn ctrl_key(ch: &str) -> KeyEvent {
    KeyEvent {
        key: Key::Text(ch.into()),
        mods: Mods {
            ctrl: true,
            ..Mods::default()
        },
    }
}

fn ctrl_shift_k() -> KeyEvent {
    KeyEvent {
        key: Key::Command('k'),
        mods: Mods {
            ctrl: true,
            cmd: true,
            shift: true,
            ..Mods::default()
        },
    }
}

fn open_via_key(h: &mut Offscreen, ev: KeyEvent) {
    send_key(h, ev.clone());
    h.turn();
    h.turn();
    assert!(
        h.runtime().popup_menu().is_none() && h.runtime().find("field-menu-menu").is_some(),
        "expected field-menu-menu after {ev:?}"
    );
}

fn exercise_field_menu(
    h: &mut Offscreen,
    board: &MemoryClipboard,
    key: &str,
    expected: &str,
    read: &dyn Fn(&mut Offscreen) -> String,
) {
    click(h, key, true);
    assert!(
        h.runtime().popup_menu().is_none() && h.runtime().find("field-menu-menu").is_some(),
        "right-click on {key} must open field-menu-menu"
    );
    click(h, "field-menu-item-select-all", false);
    assert_eq!(focus_key(h).as_deref(), Some(key));

    open_via_key(h, KeyEvent::from(Key::ContextMenu));
    click(h, "field-menu-item-cut", false);
    assert_eq!(
        (
            read(h).as_str(),
            board.text().as_deref().map(String::as_str)
        ),
        ("", Some(expected))
    );
    assert_eq!(focus_key(h).as_deref(), Some(key));

    open_via_key(h, shift_f10());
    click(h, "field-menu-item-paste", false);
    h.turn();
    assert_eq!(read(h), expected);
    assert_eq!(focus_key(h).as_deref(), Some(key));

    open_via_key(h, shift_f10());
    send_esc(h);
    assert!(h.runtime().find("field-menu-menu").is_none());
    assert_eq!(focus_key(h).as_deref(), Some(key));
}

fn check_pane_filters(h: &mut Offscreen, board: &MemoryClipboard, hit_path: &std::path::Path) {
    let hit_id = shell::id_of(h.app(), &Location::local(hit_path));
    for (view_cmd, query) in [
        ("view-columns", "note-b"),
        ("view-icons", "note-b"),
        ("view-list", "note-b"),
    ] {
        run_cmd(h, view_cmd);
        send_key(h, ctrl_key("f"));
        while h.turn() {}
        type_str(h, query);
        assert!(
            h.run_until(PATIENCE, |h| {
                crate::filter::targets::at(h.app(), 0, hit_id).is_some()
            }),
            "{view_cmd}: initial query must show matching filter result"
        );
        let field = focus_key(h).expect("filter field focused");
        assert!(field.starts_with("filter-"), "{view_cmd}: {field}");
        exercise_field_menu(h, board, &field, query, &|h| el_text(h, &field));
        assert!(
            h.run_until(PATIENCE, |h| {
                crate::filter::targets::at(h.app(), 0, hit_id).is_some()
            }),
            "{view_cmd}: pasting query back must restore matching filter result"
        );
        assert!(
            h.runtime().find(&field).is_some() && focus_key(h).as_deref() == Some(field.as_str()),
            "{view_cmd}: filter bar must stay open and focused across field menu"
        );
        send_esc(h);
    }
}

fn check_palettes(h: &mut Offscreen, board: &MemoryClipboard, visited: &std::path::Path) {
    let home = crate::launch::home_directory();
    std::fs::write(home.join("field-menu-hit.txt"), "hit").unwrap();

    // Global search (Ctrl+K): empty query, then matching query with highlighted result.
    send_key(h, ctrl_key("k"));
    wait_el(h, "palette-field");
    for ev in [KeyEvent::from(Key::ContextMenu), shift_f10()] {
        open_via_key(h, ev);
        send_esc(h);
        assert!(h.app().palette.state().is_open());
    }
    type_str(h, "field-menu-hit");
    assert!(h.run_until(PATIENCE, |h| {
        !h.app().palette.state().busy() && !h.app().palette.state().items().is_empty()
    }));
    while h.turn() {}
    exercise_field_menu(h, board, "palette-field", "field-menu-hit", &|h| {
        h.app().palette.state().edit.text.clone()
    });
    open_via_key(h, shift_f10());
    click(h, "palette-footer", false);
    assert!(
        h.runtime().find("field-menu-menu").is_none()
            && h.app().palette.state().is_open()
            && focus_key(h).as_deref() == Some("palette-field"),
        "outside click while field menu is open must dismiss only the field menu"
    );

    // Right-clicking a result row still opens the result's "Open containing folder" menu.
    let first = strata_components::search_palette::option_key(
        "palette",
        &h.app().palette.state().items()[0].id,
    );
    click(h, &first, true);
    assert!(
        h.runtime().find("palette-menu-menu").is_some()
            && h.runtime().find("field-menu-menu").is_none()
    );
    send_esc(h);
    send_esc(h);

    // Folder jump (Ctrl+Shift+K): highlighted visited result, then no matches.
    h.app().open(Location::local(visited));
    assert!(h.run_until(PATIENCE, |h| {
        h.app().browser().location_at(0) == Some(Location::local(visited))
    }));
    while h.turn() {}
    send_key(h, ctrl_shift_k());
    wait_el(h, "palette-field");
    assert!(!h.app().palette.state().items().is_empty());
    for ev in [KeyEvent::from(Key::ContextMenu), shift_f10()] {
        open_via_key(h, ev);
        assert!(h.runtime().find("palette-menu-menu").is_none());
        send_esc(h);
    }
    type_str(h, "zzzznotfound");
    exercise_field_menu(h, board, "palette-field", "zzzznotfound", &|h| {
        h.app().palette.state().edit.text.clone()
    });
    assert!(h.app().palette.state().is_open());
    send_esc(h);
}

fn check_tenxer_prompt(h: &mut Offscreen, board: &MemoryClipboard) {
    h.runtime().update(|app, tx| {
        crate::tenxer::set_mode(app, true, tx);
    });
    while h.turn() {}
    send_key(h, KeyEvent::from(Key::Text("f".into())));
    wait_el(h, "prompt-field");
    type_str(h, "note-b");
    exercise_field_menu(h, board, "prompt-field", "note-b", &|h| {
        h.app().tenxer.prompt.text().to_owned()
    });
    open_via_key(h, shift_f10());
    click(h, "header-appearance", false);
    assert!(
        h.runtime().find("field-menu-menu").is_none()
            && h.app().tenxer.prompt.is_open()
            && focus_key(h).as_deref() == Some("prompt-field"),
        "10xer footer prompt must stay open and focused across field menu outside dismiss"
    );
    send_esc(h);
}

#[test]
fn field_menus_in_filter_palette_and_tenxer_prompt() {
    hosted(
        "menus::tests::field_menus",
        "field_menus_in_filter_palette_and_tenxer_prompt",
        |mut host| {
            let board = rune::clipboard::memory();
            host.runtime().use_clipboard(&board);
            let folder = fixture();
            let sub = folder.path().join("alpha-folder");
            let hit_file = sub.join("note-b.md");
            std::fs::create_dir_all(&sub).unwrap();
            std::fs::write(&hit_file, "hello").unwrap();
            host.app().open(Location::local(folder.path()));
            assert!(host.run_until(PATIENCE, |h| {
                h.app()
                    .browser()
                    .column_entry_counts(0)
                    .is_some_and(|c| c.total == 6)
            }));
            let _ = shell::preferences(host.app());

            check_pane_filters(&mut host, &board, &hit_file);
            check_palettes(&mut host, &board, &sub);
            check_tenxer_prompt(&mut host, &board);
        },
    );
}
