// SPDX-License-Identifier: MIT

use rune::{Key, Mods, Tx};
use strata_core::model::Location;
use strata_desktop::keys::{Binding, Key as Named, KeyPress, Modifiers};

use super::super::{Action, Call, Outcome, Stage};
use super::routing::{at, note, noted, part};
use super::{MODULE, listed, mods, press};
use crate::{
    App,
    host::offscreen::Offscreen,
    slots::Entry,
    startup::{UiThread, load_settings},
    test_support::{
        PATIENCE, folder_of, in_own_process,
        view::{browser_holds, drawn, open_menu, top_of_first, wheel},
    },
};

fn a_menu_key_or_f9(p: &KeyPress) -> bool {
    [Named::Menu, Named::F10, Named::F9]
        .into_iter()
        .any(|k| p.is(Binding::plain(k).ignoring(Modifiers::all())))
}
fn reached_root(_: &mut App, _: &Call<'_>, _: &mut Tx) -> Outcome {
    note("not taken");
    Outcome::Declined
}
const WATCH: &[Action<App>] =
    &[Action::new("reached-root", reached_root).keys(&[at(Stage::Unclaimed, a_menu_key_or_f9)])];

fn parts_with_watch() -> &'static [Entry<App>] {
    struct Watch;
    crate::parts_and(vec![part::<Watch>("watch", WATCH, |_| None)]).leak()
}
fn assert_taken_nothing_opened(h: &Offscreen, ctx: &str) {
    assert_eq!(open_menu(h), None, "{ctx}");
    assert!(noted().is_empty(), "{ctx}");
}

#[test]
fn menu_keys_open_cursor_folder_partly_visible_and_deeper_column_across_views() {
    in_own_process(
        &format!(
            "{MODULE}::menu_key::menu_keys_open_cursor_folder_partly_visible_and_deeper_column_across_views"
        ),
        &[],
        || {
            let ui = UiThread::claim().expect("UI thread");
            let parts = parts_with_watch();
            let config = strata_core::storage::config_directory().join("settings.toml");
            std::fs::create_dir_all(config.parent().unwrap()).unwrap();
            let names: Vec<String> = (0..400).map(|i| format!("file-{i:03}")).collect();
            let refs: Vec<&str> = names.iter().map(String::as_str).collect();
            let big = folder_of(&refs);
            let shift = mods(false, true, false);
            let logo = Mods {
                logo: true,
                ..Default::default()
            };

            for mode in ["columns", "icons", "list"] {
                std::fs::write(&config, format!("browser_mode = \"{mode}\"\n")).unwrap();
                let mut h = Offscreen::with_parts(parts, ui, load_settings());
                let folder = listed(&mut h);
                let title = Location::local(folder.path()).display_name();

                // 1. Selected cursor, Shift+F10, Super/Shift+Menu swallowed, multi-select, unselected cursor -> folder.
                press(&mut h, Key::Home, Mods::default());
                let (sel, cursor) = browser_holds(&h);
                assert_eq!(sel, ["archive"]);
                press(&mut h, Key::Function(9), Mods::default());
                assert_eq!(noted(), ["not taken"]);

                for (k, m) in [
                    (Key::ContextMenu, Mods::default()),
                    (Key::Function(10), shift),
                ] {
                    press(&mut h, k, m);
                    assert_eq!(open_menu(&h), cursor, "{mode}");
                    press(&mut h, Key::Escape, Mods::default());
                }
                assert!(noted().is_empty());

                for m in [logo, shift] {
                    press(&mut h, Key::ContextMenu, m);
                    assert_taken_nothing_opened(&h, mode);
                }

                press(&mut h, Key::End, shift);
                let (sel, cursor) = browser_holds(&h);
                assert_eq!((sel.len(), cursor.as_deref()), (5, Some("todo.txt")));
                press(&mut h, Key::ContextMenu, Mods::default());
                assert_eq!((open_menu(&h), browser_holds(&h).0), (cursor, sel));
                press(&mut h, Key::Escape, Mods::default());
                press(&mut h, Key::Escape, Mods::default());
                press(&mut h, Key::ContextMenu, Mods::default());
                assert_eq!(open_menu(&h), Some(title));
                press(&mut h, Key::Escape, Mods::default());

                if mode == "columns" {
                    press(&mut h, Key::Home, Mods::default());
                    press(&mut h, Key::Down, Mods::default());
                    press(&mut h, Key::Right, Mods::default());
                    assert!(h.run_until(PATIENCE, |h| browser_holds(h).1.as_deref()
                        == Some("notes.txt")));
                    while h.turn() {}
                    press(&mut h, Key::ContextMenu, Mods::default());
                    assert_eq!(open_menu(&h).as_deref(), Some("notes.txt"));
                    assert!(noted().is_empty());
                    press(&mut h, Key::Escape, Mods::default());
                }

                // 2. Partly-in-view opens without scrolling; out-of-view opens nothing without scrolling.
                h.app().open(Location::local(big.path()));
                assert!(h.run_until(PATIENCE, |h| {
                    h.app().browser().active_location() == Some(Location::local(big.path()))
                        && h.app()
                            .browser()
                            .column_entry_counts(0)
                            .is_some_and(|c| c.total == 400)
                }));
                while h.turn() {}
                press(&mut h, Key::Home, Mods::default());
                let held = browser_holds(&h);
                assert_eq!(held.1.as_deref(), Some("file-000"));

                let top = top_of_first(&h);
                wheel(&mut h, -10.0, 1);
                assert!(h.run_until(PATIENCE, |h| top_of_first(h) != top));
                while h.turn() {}
                let shown = drawn(&h);
                press(&mut h, Key::ContextMenu, Mods::default());
                assert_eq!(
                    (open_menu(&h), browser_holds(&h)),
                    (held.1.clone(), held.clone())
                );
                press(&mut h, Key::Escape, Mods::default());
                assert_eq!(drawn(&h), shown);

                wheel(&mut h, -240.0, 30);
                assert!(h.run_until(PATIENCE, |h| !drawn(h).contains(&"file-000".to_owned())));
                while h.turn() {}
                let shown = drawn(&h);
                for (k, m) in [
                    (Key::ContextMenu, Mods::default()),
                    (Key::Function(10), shift),
                ] {
                    press(&mut h, k, m);
                    assert_taken_nothing_opened(&h, mode);
                    assert_eq!(
                        (drawn(&h), browser_holds(&h)),
                        (shown.clone(), held.clone())
                    );
                }
            }
        },
    );
}
